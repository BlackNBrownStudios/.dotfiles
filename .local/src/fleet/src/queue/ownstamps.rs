//! What agent-queue's own claim stamps on an item (handverbs.rs claim) and the session its own run adds.

use super::setverbs::{env, set_header};
use super::{addops, store};
use std::path::Path;

/// What an own claim stamps on item FILE, as `key value` words for fm_set:
/// the caller's account and session SID's model, each only where the header has none. An item
/// another harness worked (agent codex, claude-cloud) gets neither: a Claude session landing it
/// did not do its work.
pub(super) fn own_stamps(file: &Path, sid: &str) -> Vec<String> {
    let h = |k| store::header(file, k).unwrap_or_default();
    if !matches!(h("agent").as_str(), "" | "claude") {
        return Vec::new();
    }
    let mut kv = Vec::new();
    if h("account").is_empty() {
        kv.push(("account", addops::account("", sid)));
    }
    if h("model").is_empty() {
        kv.push(("model", addops::model("", sid)));
    }
    kv.into_iter()
        .filter(|(_, v)| !v.is_empty())
        .flat_map(|(k, v)| [k.to_string(), v])
        .collect()
}

/// The item's own dispatched run, closing or moving item FILE, goes on its `sessions:`. Dispatch claims that
/// id only after the pane is open, on its own clone, so a run that closes its item first (ar-11269) would
/// leave a copy naming no session: `show --sid` would exit 3 and the Stop hook's item-open step would block. The run
/// is the caller with AGENT_QUEUE_ITEM naming the item and AGENT_QUEUE_SID its own id; a claude started from
/// that pane inherits both under another CLAUDE_CODE_SESSION_ID and is not stamped.
pub(super) fn stamp_own_run(file: &Path) -> Result<(), i32> {
    let (sid, caller) = (env("AGENT_QUEUE_SID"), env("CLAUDE_CODE_SESSION_ID"));
    let slug = store::field(file, "slug");
    if sid.is_empty()
        || env("AGENT_QUEUE_ITEM") != slug
        || !(caller.is_empty() || caller == sid)
        || store::names_sid(file, &sid)
    {
        return Ok(());
    }
    add_session(file, &sid)
}

/// Session `sid` at the end of item FILE's `sessions:`.
pub(super) fn add_session(file: &Path, sid: &str) -> Result<(), i32> {
    let all = format!("{} {sid}", store::field(file, "sessions"));
    set_header(file, &[("sessions", all.trim_start())])
}

#[cfg(test)]
mod tests {
    use fleet_base::test_util::Scratch;

    #[test]
    fn an_own_claim_stamps_nothing_on_another_harness_or_a_header_that_has_both() {
        let s = Scratch::new("own-stamps");
        let f = s.0.join("running/1-a.md");
        crate::queue::fixture::item_file(&f, "a", "agent: codex\n", "x\n");
        assert!(super::own_stamps(&f, "sid").is_empty());
        crate::queue::fixture::item_file(&f, "a", "account: main\nmodel: opus\n", "x\n");
        assert!(super::own_stamps(&f, "sid").is_empty());
    }
}
