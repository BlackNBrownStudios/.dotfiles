//! The pause pass for work already under way (admission row `notes-continue`, plan
//! structured-popping-wozniak): one rule for a live item's follow-up, a plan's phase, a story row and
//! a split, where three rows passed the last three apart.

use crate::admission;
use std::path::Path;

/// Whether a row continues work already under way, so a paused board takes it while
/// `notes-continue` is on: a carried origin's row (a plan's phase, agent-queue's story row of an item
/// already started), or a follow-up of a live queue item. `from` is the item notes read off the
/// writer (the derived caller's, or the `#from/` notes stamped first on its outbox line), never a tag
/// the caller typed. The rows `ptask split` writes pass by the same row (split.rs).
pub(super) fn continues(origin: Option<&str>, from: Option<&str>) -> bool {
    admission::exempt(admission::CONTINUE)
        && (origin.is_some_and(|o| super::filing::CARRIED_ORIGINS.contains(&o))
            || from.is_some_and(|f| {
                let queue = agent_core::store::env_dir("AGENT_QUEUE_DIR", "queue");
                live_item(&queue, f, &fleet_base::clock::today())
            }))
}

/// Whether item `slug` of the queue at `queue` is live: queued, running or in review, or finished on
/// `day` (its done day dir), since a session files its follow-up as its item lands. A slug that names
/// no item (a session id, a runner's name) is none.
fn live_item(queue: &Path, slug: &str, day: &str) -> bool {
    use fleet_store::queue::store;
    !slug.is_empty()
        && !slug.contains('/')
        && (!store::active_copies(queue, slug).is_empty()
            || !store::slug_files(slug, &[queue.join("done").join(day)]).is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_live_item_is_active_or_done_that_day_and_a_writer_name_is_none() {
        let q = std::env::temp_dir().join(format!("notes-continue-{}", std::process::id()));
        let _ = fs::remove_dir_all(&q);
        let put = |dir: &str, slug: &str| {
            let d = q.join(dir);
            fs::create_dir_all(&d).unwrap();
            let f = d.join(format!("20261201-100000-{slug}.md"));
            fs::write(f, format!("slug: {slug}\n---\n")).unwrap();
        };
        put("queued", "ar-1");
        put("running", "ar-2");
        put("review", "ar-3");
        put("done/2026-12-30", "ar-4");
        put("done/2026-12-29", "ar-5");
        // `x-ar-6`'s file name holds `ar-6`, but its header names another item.
        put("running", "x-ar-6");
        for slug in ["ar-1", "ar-2", "ar-3", "ar-4"] {
            assert!(live_item(&q, slug, "2026-12-30"), "{slug}");
        }
        // NEGATIVE CONTROLS: done the day before, a slug the header does not name, no item, a
        // session id, a path.
        for slug in ["ar-5", "ar-6", "ar-9", "abcdef0123456789", "", "../ar-2"] {
            assert!(!live_item(&q, slug, "2026-12-30"), "{slug}");
        }
        let _ = fs::remove_dir_all(&q);
    }
}
