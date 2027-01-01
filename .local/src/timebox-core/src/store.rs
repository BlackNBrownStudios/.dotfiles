//! Persistence: the append-only JSONL event log (source of truth) and the atomically
//! rewritten JSON snapshot (a rebuildable cache of live state).

use crate::event::Event;
use crate::state::Snapshot;
use agent_core::files;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The exclusive lock on the snapshot at `path` (`<path>.lock`), waiting for any holder. A run
/// takes it before [`load_snapshot`] and keeps it past [`save_snapshot`], so a Waybar poll and a
/// command at once never both catch up the same lap or save over each other's change.
pub fn lock(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    files::flock(&files::with_suffix(path, ".lock"))
}

/// What [`load_snapshot`] found: the snapshot, and where it moved a file it could not parse.
pub struct Loaded {
    pub snap: Snapshot,
    pub set_aside: Option<SetAside>,
}

/// A snapshot that did not parse, moved to `to` so the next save cannot erase its timers.
pub struct SetAside {
    pub to: PathBuf,
    pub why: String,
}

/// Load the live snapshot; a missing file is a fresh default. A file that does not parse is moved
/// aside to `<path>.corrupt-<stamp>` and the run starts fresh, with [`Loaded::set_aside`] saying
/// where it went, so the caller can say so and the first save does not write over it. Any other
/// read failure is the error: a run that took an unreadable file for an empty one would erase it.
pub fn load_snapshot(path: &Path) -> io::Result<Loaded> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(Loaded {
                snap: Snapshot::default(),
                set_aside: None,
            })
        }
        Err(e) => return Err(e),
    };
    match serde_json::from_slice(&bytes) {
        Ok(snap) => Ok(Loaded {
            snap,
            set_aside: None,
        }),
        Err(e) => {
            let stamp = jiff::ZonedDateTime::now().strftime("%Y%m%dT%H%M%S%.3f");
            let to = files::with_suffix(path, &format!(".corrupt-{stamp}"));
            #[allow(
                clippy::disallowed_methods,
                reason = "a real move: the corrupt snapshot to its set-aside name, kept for a human"
            )]
            fs::rename(path, &to)?;
            let set_aside = Some(SetAside {
                to,
                why: e.to_string(),
            });
            Ok(Loaded {
                snap: Snapshot::default(),
                set_aside,
            })
        }
    }
}

/// Write the snapshot whole through [`files::replace`], so a reader never sees half of it.
pub fn save_snapshot(path: &Path, snap: &Snapshot) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    files::replace(path, serde_json::to_string_pretty(snap)?)
}

/// Append one event as a JSON line to the log (create + O_APPEND).
pub fn append_event(path: &Path, ev: &Event) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let line = serde_json::to_string(ev)?;
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(line.as_bytes())?;
    f.write_all(b"\n")
}

/// Read every event from the log, skipping any line that fails to parse (forward-compat:
/// a malformed or partially-written trailing line never aborts a stats read).
pub fn read_events(path: &Path) -> Vec<Event> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<Event>(l).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::EventKind;
    use jiff::Timestamp;

    #[test]
    fn snapshot_roundtrip_atomic() {
        let dir = std::env::temp_dir().join(format!("timebox-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("state.json");
        let mut snap = Snapshot::default();
        snap.start(Timestamp::now(), "op", Some(1500), Some(true));
        save_snapshot(&path, &snap).unwrap();
        let back = load_snapshot(&path).unwrap().snap;
        assert!(back.stopwatches.contains_key("op"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Two runs at once, each holding the lock from load to save and adding its own stopwatch:
    /// a save made from a stale load would drop the other's, so every one must be there after.
    #[test]
    fn two_writers_under_the_lock_lose_no_stopwatch() {
        let dir = std::env::temp_dir().join(format!("timebox-lock-{}", std::process::id()));
        let path = dir.join("state.json");
        let writers: Vec<_> = ["a", "b"]
            .into_iter()
            .map(|who| {
                let path = path.clone();
                std::thread::spawn(move || {
                    for i in 0..25 {
                        let _held = lock(&path).unwrap();
                        let mut snap = load_snapshot(&path).unwrap().snap;
                        snap.start(Timestamp::now(), &format!("{who}-{i}"), None, None);
                        save_snapshot(&path, &snap).unwrap();
                    }
                })
            })
            .collect();
        for w in writers {
            w.join().unwrap();
        }
        assert_eq!(load_snapshot(&path).unwrap().snap.stopwatches.len(), 50);
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(
            names
                .iter()
                .all(|n| n == "state.json" || n == "state.json.lock"),
            "no temp left: {names:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A snapshot that does not parse is moved aside whole and named, the run starts fresh, and
    /// the save after it leaves the set-aside file as it was.
    #[test]
    fn corrupt_snapshot_is_set_aside_not_erased() {
        let dir = std::env::temp_dir().join(format!("timebox-corrupt-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("state.json");
        fs::write(&path, b"{\"stopwatches\": {\"op\": tru").unwrap();
        let loaded = load_snapshot(&path).unwrap();
        assert!(loaded.snap.stopwatches.is_empty());
        let aside = loaded.set_aside.expect("a corrupt file is reported");
        assert!(!aside.why.is_empty());
        assert!(!path.exists(), "moved, not copied");
        save_snapshot(&path, &loaded.snap).unwrap();
        assert_eq!(
            fs::read(&aside.to).unwrap(),
            b"{\"stopwatches\": {\"op\": tru"
        );
        assert!(load_snapshot(&path).unwrap().set_aside.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_snapshot_is_fresh_and_sets_nothing_aside() {
        let path =
            std::env::temp_dir().join(format!("timebox-none-{}/state.json", std::process::id()));
        let loaded = load_snapshot(&path).unwrap();
        assert!(loaded.snap.stopwatches.is_empty() && loaded.set_aside.is_none());
    }

    #[test]
    fn event_append_and_read_skips_garbage() {
        let dir = std::env::temp_dir().join(format!("timebox-ev-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("events.jsonl");
        append_event(&path, &Event::new(Timestamp::now(), EventKind::Start, "op")).unwrap();
        // a corrupt trailing line must not break the read
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"{not json}\n").unwrap();
        let evs = read_events(&path);
        assert_eq!(evs.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
