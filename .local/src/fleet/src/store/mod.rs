//! Shared persistence and reads below the fleet actors.

pub mod caller;
pub mod drop;
pub mod set;
pub mod text;

/// A write reaches the other machines at once: store-sync pushes the queue and asks (it does
/// nothing when they are clean). Only when `dir` is in the store, and never under the hook's
/// own sync (AGENT_STORE_HOOK, as in agent-queue). A read verb starts none: the hub reads `list`
/// twice per board read, and each read's sync committed and merged the store it watches, whose
/// merge started the next read (razer, 2026-12-07: about 1800 lists and 187 store-sync commits an
/// hour). A read sees the store as of the last sync, the trade agent-queue made in ar-7705.
pub(crate) fn sync_after(dir: &std::path::Path) {
    if std::env::var_os("AGENT_STORE_HOOK").is_some_and(|v| !v.is_empty())
        || !dir.starts_with(agent_core::store::root())
    {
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
/// replaced by only the new part.
pub fn read_back(file: &std::path::Path) -> Option<String> {
    agent_core::files::read_or_empty(file)
        .inspect_err(|e| eprintln!("{}: unreadable, left as it is: {e}", file.display()))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::read_back;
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
    }
}
