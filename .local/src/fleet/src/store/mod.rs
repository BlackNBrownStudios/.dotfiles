//! Shared persistence and reads below the fleet actors.

pub mod accounts;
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
/// A write under `dir` goes to the other machines: it is the store's, and no write under the
/// store hook's own sync.
pub(crate) fn shared(dir: &std::path::Path) -> bool {
    std::env::var_os("AGENT_STORE_HOOK").is_none_or(|v| v.is_empty())
        && dir.starts_with(agent_core::store::root())
}

pub(crate) fn sync_after(dir: &std::path::Path) {
    if !shared(dir) {
        return;
    }
    let _ = crate::status(
        std::process::Command::new("store-sync")
            .args(["--now", "--bg"])
            .env("AGENT_STORE_HOOK", "1")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
}
