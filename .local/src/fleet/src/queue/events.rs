//! What the queue asks dispatch to do now, as a file in <queue dir>/events: `<slug>.start`, start this
//! queued item (writers::start_at_add), and `<row id>.pull`, an item of this row closed ok, so pull the
//! rows gated `#after/` it (moveverbs.rs). The queue writes one and wakes dispatch, and never runs it:
//! dispatch takes them (`fleet-dispatch serve-events`, dispatch/events.rs) on the write
//! (fleet-dispatch-events.path) and on each timed pass, on the lease holder, which gets another machine's through the store sync.
//!
//! An event is served once at most. One that is lost, or whose start fails, leaves its item in queued/ and
//! its rows on the board, where a pass finds them, so nothing here is retried.

use super::add::Setting;
use super::addops::die;
use super::moveverbs::world;
use super::reads::setting;
use super::setverbs::exclusive;
use super::writers::dispatch_held;
use super::{gate, itemevent, store};
use std::fs::DirEntry;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// One thing asked of dispatch.
#[derive(Debug, PartialEq)]
pub enum Ask {
    /// Start this queued item.
    Start(String),
    /// Pull the rows gated after this row id; `queue_only` queues them and starts none.
    Pull { id: String, queue_only: bool },
}

impl Ask {
    /// The event's file name, and its text, which `read` reads back.
    fn parts(&self) -> (String, String) {
        match self {
            Ask::Start(slug) => (format!("{slug}.start"), format!("start\t{slug}\n")),
            Ask::Pull { id, queue_only } => {
                let only = if *queue_only { "\tqueue-only" } else { "" };
                (format!("{id}.pull"), format!("pull\t{id}{only}\n"))
            }
        }
    }
}

/// An event's text as what it asks; None for one that is half written or names no event.
fn read(text: &str) -> Option<Ask> {
    let (kind, rest) = text.trim_end().split_once('\t')?;
    let (id, queue_only) = match rest.split_once('\t') {
        None => (rest, false),
        Some((id, "queue-only")) => (id, true),
        Some(_) => return None,
    };
    match kind {
        _ if id.is_empty() => None,
        "start" if !queue_only => Some(Ask::Start(id.into())),
        "pull" => Some(Ask::Pull {
            id: id.into(),
            queue_only,
        }),
        _ => None,
    }
}

/// One plain file name that is no dotfile: a row key of another shape is a hand-written row's text, which
/// no `#after/` tag can name.
pub(super) fn plain(name: &str) -> bool {
    !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// The event written whole, in place of an older one of the same name.
fn write(dir: &Path, ask: &Ask) -> Result<(), String> {
    let (name, text) = ask.parts();
    if !plain(&name) {
        return Err(format!("{name} names no slug or row id"));
    }
    let d = dir.join("events");
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let file = d.join(&name);
    agent_core::files::replace_private(&file, text.as_bytes())
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// The event written under the queue lock, then the wake that has dispatch read it. The caller holds no
/// lock. Err when it could not be written, its why already said.
pub(super) fn ask(s: &Setting, ask: &Ask) -> Result<(), i32> {
    {
        let _lock = exclusive(s)?;
        write(&s.dir, ask).map_err(die)?;
    }
    let (_, text) = ask.parts();
    let why = format!("asked: {}", text.trim_end().replace('\t', " "));
    itemevent::wake(&s.wake_lib(), "wake", &why);
    Ok(())
}

/// The events in `dir`, oldest first, each removed as it is read. A start whose item is no longer queued
/// (a pass started it first, or it was dropped) is left out. The caller holds the queue lock.
fn take(dir: &Path) -> Vec<Ask> {
    let Ok(rd) = std::fs::read_dir(dir.join("events")) else {
        return Vec::new();
    };
    let mut files: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .filter(is_event)
        .map(|e| {
            let at = e.metadata().and_then(|m| m.modified());
            (at.unwrap_or(SystemTime::UNIX_EPOCH), e.path())
        })
        .collect();
    files.sort();
    let mut out = Vec::new();
    for (_, f) in files {
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        // Read but not removed, it would be served again on every pass.
        if let Err(e) = std::fs::remove_file(&f) {
            eprintln!("agent-queue: {} not taken: {e}", f.display());
            continue;
        }
        out.extend(read(&text).filter(|a| match a {
            Ask::Start(slug) => queued(dir, slug),
            Ask::Pull { .. } => true,
        }));
    }
    out
}

fn is_review(dir: &Path, slug: &str) -> bool {
    matches!(gate::find_item(dir, slug), Ok(Some(f)) if store::is_review(&f))
}

fn queued(dir: &Path, slug: &str) -> bool {
    matches!(gate::find_item(dir, slug), Ok(Some(f)) if store::state_of(dir, &f.to_string_lossy()) == "queued")
}

fn is_event(e: &DirEntry) -> bool {
    plain(&e.file_name().to_string_lossy())
}

/// What was asked since the last call, each event handed over once; a start asked before the dispatch hold
/// went up is dropped here, its item queued, unless it is a review the hold does not keep. The store is synced only when one was taken, as every kick
/// asks. Err is an exit code, its why already said.
pub fn taken() -> Result<Vec<Ask>, i32> {
    let s = setting()?;
    // Most kicks find none, and that read needs no lock.
    if !std::fs::read_dir(s.dir.join("events")).is_ok_and(|d| d.flatten().any(|e| is_event(&e))) {
        return Ok(Vec::new());
    }
    let mut taken = {
        let _lock = exclusive(&s)?;
        take(&s.dir)
    };
    crate::store::sync_after(&s.dir);
    let is_start = |a: &Ask| matches!(a, Ask::Start(_));
    if taken.iter().any(is_start) {
        let w = world(&s)?;
        if let Some(why) = dispatch_held(&w, "a start asked for", false) {
            eprintln!("{why}");
            let review = |a: &Ask| matches!(a, Ask::Start(slug) if is_review(&s.dir, slug));
            let past = taken.iter().any(review) && dispatch_held(&w, "a review", true).is_none();
            taken.retain(|a| !is_start(a) || (past && review(a)));
        }
    }
    Ok(taken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write as file, Scratch};

    #[test]
    fn each_event_is_taken_once_and_a_start_only_while_its_item_is_queued() {
        let s = Scratch::new("events");
        let d = &s.0;
        for (state, slug) in [("queued", "ar-1"), ("running", "ar-2")] {
            crate::queue::fixture::item_file(
                &d.join(state).join(format!("20261221T100000-{slug}.md")),
                slug,
                "",
                "x\n",
            );
        }
        let pull = |id: &str, queue_only| Ask::Pull {
            id: id.into(),
            queue_only,
        };
        write(d, &Ask::Start("ar-1".into())).unwrap();
        write(d, &Ask::Start("ar-1".into())).unwrap();
        write(d, &Ask::Start("ar-2".into())).unwrap();
        write(d, &pull("ar-3", false)).unwrap();
        write(d, &pull("ar-4", true)).unwrap();
        // A half-written one, and a file that is no event.
        file(&d.join("events/.ar-5.start"), "start");
        file(&d.join("events/ar-6.start"), "");
        let got = take(d);
        assert_eq!(got.len(), 3, "{got:?}");
        for a in [
            pull("ar-3", false),
            pull("ar-4", true),
            Ask::Start("ar-1".into()),
        ] {
            assert!(got.contains(&a), "{a:?} not in {got:?}");
        }
        assert!(take(d).is_empty());
    }

    #[test]
    fn a_key_that_is_no_file_name_writes_no_event() {
        let s = Scratch::new("events-name");
        assert!(write(&s.0, &Ask::Start("../x".into())).is_err());
        assert!(write(&s.0, &Ask::Start("a b".into())).is_err());
        assert!(!s.0.join("events").exists());
    }

    #[test]
    fn a_text_that_names_no_event_reads_as_none() {
        for t in [
            "",
            "start",
            "start\t",
            "stop\tar-1",
            "start\tar-1\tqueue-only",
            "pull\tar-1\tx",
        ] {
            assert_eq!(read(t), None, "{t:?}");
        }
    }
}
