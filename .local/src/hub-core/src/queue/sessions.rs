//! Each queue item's own session, joined from the fleet state document fleet-sessions writes:
//! the record a Queue row reads its stuck state, session and CI cells from.

use std::collections::HashMap;

use serde_json::Value;

/// A running item's own session in fleet-sessions' state: its bucket, idle minutes and why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Health {
    pub bucket: String,
    pub idle_min: Option<i64>,
    pub reason: String,
    /// Its tmux window, `lab/dotfiles-agent-10:1` (the record's `target`).
    pub target: String,
    /// Its PR's CI state as fleet-sessions words it (`open_pr_ci`: PASS, PENDING, FAIL, NOSTART),
    /// None with no PR.
    pub ci: Option<String>,
}

impl Health {
    /// `STALLED 42m idle: PR #2487 CI red`, the state cell's hover.
    pub fn line(&self) -> String {
        let idle = self
            .idle_min
            .map_or(String::new(), |m| format!(" {m}m idle"));
        format!("{}{idle}: {}", self.bucket, self.reason)
    }
}

/// Each item slug's own session (`item.is` is `own`, its `slug` and every `also` slug) in the
/// fleet state document at `path`. None when the document is missing, unreadable, older than
/// `FLEET_STATE_STALE_SECS` at `now` (epoch seconds), names a silent worker, or holds no own
/// session at all, so no row reads `no session` for want of a full read. Of two own sessions on
/// one slug, one that is not STALLED wins: the item is being worked, and the row's session and CI
/// cells show that one.
pub fn sessions(path: &std::path::Path, now: i64) -> Option<HashMap<String, Health>> {
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let at = doc["generated_epoch"].as_i64()?;
    let silent = doc["silent"].as_array().is_some_and(|a| !a.is_empty());
    if now - at > crate::home::FLEET_STATE_STALE_SECS || silent {
        return None;
    }
    let mut out: HashMap<String, Health> = HashMap::new();
    for s in doc["sessions"].as_array()? {
        if s["item"]["is"].as_str() != Some("own") {
            continue;
        }
        let also = s["item"]["also"].as_array().into_iter().flatten();
        let slugs = std::iter::once(&s["item"]["slug"]).chain(also);
        let h = Health {
            bucket: s["bucket"].as_str().unwrap_or_default().to_string(),
            idle_min: s["idle_min"].as_i64(),
            reason: s["reason"].as_str().unwrap_or_default().to_string(),
            target: s["target"].as_str().unwrap_or_default().to_string(),
            ci: s["ci"]
                .as_str()
                .filter(|c| !c.is_empty())
                .map(str::to_string),
        };
        for slug in slugs.filter_map(Value::as_str).filter(|s| !s.is_empty()) {
            match out.get(slug) {
                Some(old) if old.bucket != "STALLED" || h.bucket == "STALLED" => {}
                _ => {
                    out.insert(slug.to_string(), h.clone());
                }
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A session cell: the window's name without its world and pane, `lab/dotfiles-agent-10:1` ->
/// `dotfiles-agent-10`.
pub(super) fn session_name(target: &str) -> &str {
    let t = target.rsplit_once('/').map_or(target, |(_, t)| t);
    t.split_once(':').map_or(t, |(t, _)| t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_reads_each_items_own_session_from_a_fresh_fleet_state() {
        let dir = std::env::temp_dir().join(format!("hub-queue-sessions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        let doc = |at: i64| {
            serde_json::json!({"generated_epoch": at, "sessions": [
                {"bucket": "STALLED", "idle_min": 61, "reason": "idle", "target": "lab/p-agent-1:1", "ci": "PENDING", "item": {"slug": "a", "is": "own"}},
                {"bucket": "DONE", "idle_min": 5, "reason": "done", "item": {"slug": "b", "is": "moved"}},
                {"bucket": "CHAT", "item": null},
                {"bucket": "STALLED", "idle_min": 30, "reason": "idle", "item": {"slug": "c", "is": "own"}},
                {"bucket": "WORKING", "idle_min": 1, "reason": "busy", "ci": null, "item": {"slug": "d", "is": "own", "also": ["c"]}},
            ]})
            .to_string()
        };
        std::fs::write(&path, doc(1000)).unwrap();
        let m = sessions(&path, 1100).expect("fresh");
        assert_eq!(
            m.len(),
            3,
            "only own sessions join, `also` slugs too: {m:?}"
        );
        assert_eq!(m["a"].bucket, "STALLED");
        assert_eq!(m["a"].idle_min, Some(61));
        assert_eq!(m["a"].target, "lab/p-agent-1:1");
        assert_eq!(m["a"].ci.as_deref(), Some("PENDING"));
        assert_eq!(m["d"].ci, None, "a session with no PR has no CI");
        assert_eq!(m["c"].bucket, "WORKING", "the session working it wins");
        // NEGATIVE CONTROLS: a silent worker, or no own session at all, reads as not read.
        let silent = serde_json::json!({"generated_epoch": 1000, "silent": [{"host": "mini", "why": "ssh"}],
            "sessions": [{"bucket": "WORKING", "item": {"slug": "a", "is": "own"}}]});
        std::fs::write(&path, silent.to_string()).unwrap();
        assert_eq!(sessions(&path, 1100), None);
        std::fs::write(&path, r#"{"generated_epoch": 1000, "sessions": []}"#).unwrap();
        assert_eq!(sessions(&path, 1100), None);
        std::fs::write(&path, doc(1000)).unwrap();
        // NEGATIVE CONTROLS: stale, missing and unparseable read as not read.
        assert_eq!(
            sessions(&path, 1000 + crate::home::FLEET_STATE_STALE_SECS + 1),
            None
        );
        assert_eq!(sessions(&dir.join("none.json"), 1100), None);
        std::fs::write(&path, "{").unwrap();
        assert_eq!(sessions(&path, 1100), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_session_cell_is_the_window_without_its_world_or_pane() {
        assert_eq!(session_name("lab/dotfiles-agent-10:1"), "dotfiles-agent-10");
        assert_eq!(session_name("hub/dotfiles:14"), "dotfiles");
        // NEGATIVE CONTROL: a bare name is kept whole.
        assert_eq!(session_name("bare"), "bare");
    }
}
