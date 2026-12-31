//! The needs:workflow-scope route for an ask blocked on the gh `workflow` scope: the asker's queue
//! item goes back to the queue tagged for a worker whose gh token holds the scope, and no ask is
//! filed. Why (ar-10083): asks XU0Qdb and dKGEOX waited on the human for the scope while a worker
//! held it.

use super::sys::{self, run, Env, Opt};
use fleet_base::json::Value;
use std::fs;

/// The blocker cause of the gh `workflow` scope (human-actions.conf), which a fleet worker's token
/// may hold: fleet-dispatch keeps an item tagged `needs:workflow-scope` on such a host.
pub(super) const CAUSE: &str = ":local-auth-state-gh-workflow";
/// The words that name the gh token's scope itself. human-actions.conf's row also matches a loose
/// "add ... workflow scope", which a design question can carry, so a derived blocker routes only on these.
pub(super) const WORDS: &str = "gh auth (refresh|login)[^.;]*(-s|--scopes?)[ =]*workflow|token[^.;?]*workflow scope|workflow scope[^.;?]*token";
pub(crate) const TAG: &str = "needs:workflow-scope";

/// Tags `tags` plus the workflow-scope tag, or None when they carry it already: an item already kept
/// on a scoped host that still lacks the scope is the human's to fix, and a requeue would loop.
pub(crate) fn with_tag(tags: &str) -> Option<String> {
    let mut t: Vec<&str> = tags.split_whitespace().collect();
    if t.contains(&TAG) {
        return None;
    }
    t.push(TAG);
    Some(t.join(" "))
}

/// The item's tags with the scope tag added, when dispatch can move it to a worker: running (one
/// held on an ask or in review has work in flight here), not tagged yet, and neither red nor
/// stacked (`after`), which stay on this machine.
fn movable(item: &Value) -> Option<String> {
    let state = item.at("state").as_str().unwrap_or_default();
    let tags = item.at("tags").as_str().unwrap_or_default();
    let stacked = match item.at("after") {
        Value::Null => false,
        Value::Str(a) => !a.is_empty(),
        _ => true,
    };
    if state != "running" || stacked || tags.split_whitespace().any(|t| t == "red") {
        return None;
    }
    with_tag(tags)
}

/// Whether the dispatch hosts snapshot (AGENT_ASK_HOSTS_SNAP, the `hosts --json` array a pass
/// writes) lists a machine with `ghwf` in its kit: its gh token holds the workflow scope. The lease
/// holder's row counts too, for a pass starts a needs:workflow-scope item there when it holds it. No
/// snapshot, or one that does not parse, reads as none.
fn scoped_worker(env: &Env) -> bool {
    let Ok(raw) = fs::read_to_string(env.ctx.s("AGENT_ASK_HOSTS_SNAP")) else {
        return false;
    };
    fleet_base::json::parse(&raw).is_some_and(|rows| {
        rows.items().iter().any(|r| {
            r.at("kit")
                .items()
                .iter()
                .any(|k| k.as_str() == Some("ghwf"))
        })
    })
}

/// Requeue the session's item (AGENT_QUEUE_ITEM) for a worker holding the scope: tag it, move it
/// back to the queue `--if` it is still in the state read, and refuse the post (Err 2) with the
/// session told to wind down. Ok when the ask should be filed as before: no item, an item it cannot
/// move (`movable`), no `ghwf` worker in the snapshot, or a queue call that fails (a failed move
/// puts the tags back).
pub(super) fn requeue(env: &Env, blocker: &str) -> Result<(), i32> {
    let slug = std::env::var("AGENT_QUEUE_ITEM").unwrap_or_default();
    if slug.is_empty() {
        return Ok(());
    }
    let q = env.ctx.s("AGENT_ASK_QUEUE_CMD");
    let shown = run(&sys::with(q, &["show", &slug, "--json"]), &Opt::quiet());
    let Some(item) = fleet_base::json::parse(&shown.out) else {
        return Ok(());
    };
    let Some(tags) = movable(&item).filter(|_| scoped_worker(env)) else {
        return Ok(());
    };
    let set = |t: &str| {
        run(
            &sys::with(q, &["set", &slug, &format!("tags={t}")]),
            &Opt::quiet(),
        )
        .ok()
    };
    if !set(&tags) {
        return Ok(());
    }
    let state = item.at("state").as_str().unwrap_or_default();
    let mv = ["move", &slug, "queued", "--cause", "blocked", "--if", state];
    if !run(&sys::with(q, &mv), &Opt::quiet()).ok() {
        let undo = if set(item.at("tags").as_str().unwrap_or_default()) {
            "put its tags back"
        } else {
            "could not put its tags back either"
        };
        eprintln!(
            "agent-ask post: could not move {slug} back to the queue, so {undo}; filing the ask"
        );
        return Ok(());
    }
    eprintln!("agent-ask post: no ask filed: a fleet worker's gh token holds the workflow scope ({blocker}), so {slug} is tagged {TAG} and back in the queue for dispatch to restart there. Stop here and wind down without auto.");
    Err(2)
}

#[cfg(test)]
mod tests {
    use super::{movable, with_tag};

    #[test]
    fn the_scope_tag_is_added_once() {
        assert_eq!(with_tag("").as_deref(), Some("needs:workflow-scope"));
        assert_eq!(
            with_tag("docs  hold:gpu").as_deref(),
            Some("docs hold:gpu needs:workflow-scope")
        );
        assert_eq!(with_tag("docs needs:workflow-scope"), None);
    }

    #[test]
    fn only_a_running_item_neither_red_nor_stacked_moves() {
        let tags = |j: &str| movable(&fleet_base::json::parse(j).unwrap());
        assert_eq!(
            tags(r#"{"state":"running","tags":"tier3","after":null}"#).as_deref(),
            Some("tier3 needs:workflow-scope")
        );
        assert_eq!(
            tags(r#"{"state":"running","tags":"red","after":null}"#),
            None
        );
        assert_eq!(
            tags(r#"{"state":"running","tags":"","after":"ar-1"}"#),
            None
        );
        for held in ["queued", "review"] {
            let item = format!(r#"{{"state":"{held}","tags":"","after":null}}"#);
            assert_eq!(tags(&item), None, "{held}");
        }
    }
}
