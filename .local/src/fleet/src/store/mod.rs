//! Shared persistence and reads below the fleet actors.

pub mod caller;
pub mod drop;
pub mod set;
pub mod text;

/// A write under `dir` goes to the other machines: it is the store's, and no write under the
/// store hook's own sync.
pub(crate) fn shared(dir: &std::path::Path) -> bool {
    std::env::var_os("AGENT_STORE_HOOK").is_none_or(|v| v.is_empty())
        && dir.starts_with(agent_core::store::root())
}

/// A write reaches the other machines at once: store-sync pushes the queue and asks (it does
/// nothing when they are clean). Only when `dir` is in the store, and never under the hook's
/// own sync (AGENT_STORE_HOOK, as in agent-queue). A read verb starts none: the hub reads `list`
/// twice per board read, and each read's sync committed and merged the store it watches, whose
/// merge started the next read (razer, 2026-12-07: about 1800 lists and 187 store-sync commits an
/// hour). A read sees the store as of the last sync, the trade agent-queue made in ar-7705.
pub(crate) fn sync_after(dir: &std::path::Path) {
    if !shared(dir) {
        return;
    }
    let _ = fleet_base::status(
        std::process::Command::new("store-sync")
            .args(["--now", "--bg"])
            .env("AGENT_STORE_HOOK", "1")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
}

/// The text of a file the caller is about to write back: empty when there is none
/// ([`agent_core::files::read_or_empty`]). None when it is there and unreadable (a disk error, one
/// byte that is not UTF-8), with the file named on stderr: the caller skips its write and leaves the
/// file as it is, since what it would write carries over what it read and an unread file would be
/// replaced by only the new part. For a file the human owns; a fleet state file the next pass must
/// write again takes [`read_or_set_aside`].
pub fn read_back(file: &std::path::Path) -> Option<String> {
    agent_core::files::read_or_empty(file)
        .inspect_err(|e| eprintln!("{}: unreadable, left as it is: {e}", file.display()))
        .ok()
}

/// [`read_back`] for a state file the fleet owns and writes every pass: one whose bytes are bad (not
/// UTF-8) is renamed to the hidden `.<name>.unreadable-<epoch>` beside it, its bytes kept for a look,
/// and reads as empty, so the caller starts it afresh. Left in place, it would hold the caller's guard
/// off on every later pass. Any other failure (EMFILE, EACCES, EIO, a directory) can pass with the
/// next pass, and the file may hold good state, so it is left as it is and reads None, as is a bad
/// file that cannot be moved.
pub fn read_or_set_aside(file: &std::path::Path) -> Option<String> {
    let e = match agent_core::files::read_or_empty(file) {
        Ok(text) => return Some(text),
        Err(e) if e.kind() != std::io::ErrorKind::InvalidData => {
            eprintln!("{}: unreadable ({e}), left as it is", file.display());
            return None;
        }
        Err(e) => e,
    };
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let aside = file.with_file_name(format!(".{name}.unreadable-{}", fleet_base::clock::now()));
    #[allow(
        clippy::disallowed_methods,
        reason = "a real move: the unreadable state file, whole, to its set-aside name"
    )]
    let moved = std::fs::rename(file, &aside);
    match moved {
        Ok(()) => {
            eprintln!(
                "{}: unreadable ({e}), moved to {} and started afresh",
                file.display(),
                aside.display()
            );
            Some(String::new())
        }
        Err(r) => {
            eprintln!(
                "{}: unreadable ({e}) and not moved aside ({r}), left as it is",
                file.display()
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{read_back, read_or_set_aside};
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_missing_file_reads_empty_and_an_unreadable_one_reads_none() {
        let s = Scratch::new("store-read-back");
        let f = s.0.join("f");
        assert_eq!(read_back(&f).as_deref(), Some(""));
        std::fs::write(&f, "a\n").unwrap();
        assert_eq!(read_back(&f).as_deref(), Some("a\n"));
        std::fs::write(&f, b"a\xff\n").unwrap();
        assert_eq!(read_back(&f), None, "a bad byte is no empty file");
        assert_eq!(read_back(&s.0), None, "nor is a directory");
        assert_eq!(
            std::fs::read(&f).unwrap(),
            b"a\xff\n",
            "and it is left as it is"
        );
    }

    #[test]
    fn an_unreadable_state_file_is_moved_aside_whole_and_reads_empty() {
        let s = Scratch::new("store-set-aside");
        let f = s.0.join("f.tsv");
        assert_eq!(read_or_set_aside(&f).as_deref(), Some(""));
        std::fs::write(&f, "a\n").unwrap();
        assert_eq!(read_or_set_aside(&f).as_deref(), Some("a\n"));
        std::fs::write(&f, b"a\xff\n").unwrap();
        assert_eq!(read_or_set_aside(&f).as_deref(), Some(""));
        assert!(!f.exists(), "the next write starts it afresh");
        let kept: Vec<_> = std::fs::read_dir(&s.0).unwrap().flatten().collect();
        assert_eq!(kept.len(), 1);
        let name = kept[0].file_name().to_string_lossy().into_owned();
        assert!(name.starts_with(".f.tsv.unreadable-"), "{name}");
        assert_eq!(std::fs::read(kept[0].path()).unwrap(), b"a\xff\n");
    }

    #[test]
    fn a_state_file_that_fails_for_another_reason_is_left_in_place() {
        let s = Scratch::new("store-set-aside-other");
        let d = s.0.join("d");
        std::fs::create_dir(&d).unwrap();
        std::fs::write(d.join("keep"), "a\n").unwrap();
        assert_eq!(
            read_or_set_aside(&d),
            None,
            "no InvalidData, so no set-aside"
        );
        assert!(d.join("keep").is_file(), "and it stays where it was");
        let kept: Vec<_> = std::fs::read_dir(&s.0).unwrap().flatten().collect();
        assert_eq!(kept.len(), 1, "nothing moved beside it");
    }
}
