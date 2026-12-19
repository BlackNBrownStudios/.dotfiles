//! The one reader of when a launched session is ready for its brief: the `ready` field every
//! harness states in `harnesses.json` (claude included). A harness's ready is one of:
//!   `{"signal": "pane-text", "text": {"<permission mode>": "<what the pane shows once that mode is on>"}}`
//!       an interactive TUI: the launcher waits for the text (`claude-acct trust`, which also
//!       answers the folder trust prompt), and a mode the object leaves out shows nothing to wait on;
//!   `{"signal": "none", "why": "<why its pane takes no later input>"}`
//!       a run whose brief is an argument of its command: there is nothing to wait for.
//! The wait itself stays claude-acct's one bounded loop (`park/sys.rs` `poll_until`): a TUI dialog
//! has no event.

use serde_json::Value;

/// The text the harness's pane shows once `mode` is on, empty when it has none to wait for. Err
/// carries the reason the map cannot say (unreadable, no entry for the harness, no `ready` on it,
/// or one that breaks the shape above), with where it was read: the pane is already launched, so
/// a caller that cannot know its readiness says so and does not wait.
pub fn launch_ready(map: &str, harness: &str, mode: &str) -> Result<String, String> {
    unread(map, harness, mode).map_err(|why| format!("{why} (ready in {map})"))
}

fn unread(map: &str, harness: &str, mode: &str) -> Result<String, &'static str> {
    let raw = std::fs::read_to_string(map).map_err(|_| "the map cannot be read")?;
    if raw.trim().is_empty() {
        return Err("the map is empty");
    }
    let root: Value = serde_json::from_str(&raw).map_err(|_| "the map cannot be read")?;
    let entry = root
        .get("harnesses")
        .and_then(|h| h.get(harness))
        .filter(|e| e.is_object())
        .ok_or("no entry for it")?;
    let ready = entry
        .get("ready")
        .filter(|r| r.is_object())
        .ok_or("it states no ready")?;
    match ready.get("signal").and_then(Value::as_str) {
        Some("none") => match ready.get("why").and_then(Value::as_str) {
            Some(why) if !why.trim().is_empty() => Ok(String::new()),
            _ => Err("its ready none names no why"),
        },
        Some("pane-text") => {
            let text = ready
                .get("text")
                .and_then(Value::as_object)
                .filter(|t| t.values().all(Value::is_string))
                .ok_or("its ready text is not an object of strings")?;
            Ok(text
                .get(mode)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string())
        }
        _ => Err("its ready signal is not pane-text or none"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(dir: &std::path::Path, body: &str) -> String {
        let p = dir.join("harnesses.json");
        std::fs::write(&p, body).unwrap();
        p.to_str().unwrap().to_string()
    }

    fn scratch(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("launch-ready-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const MAP: &str = r#"{"harnesses": {
        "claude": {"ready": {"signal": "pane-text", "text": {"bypassPermissions": "bypass permissions on", "plan": "plan mode on"}}},
        "codex": {"ready": {"signal": "none", "why": "its brief is an argument of its command"}},
        "bare": {}, "loose": {"ready": "now"}, "odd": {"ready": {"signal": "sleep"}},
        "mute": {"ready": {"signal": "none"}}, "blank": {"ready": {"signal": "none", "why": "  "}},
        "texty": {"ready": {"signal": "pane-text", "text": "bypass permissions on"}},
        "numeric": {"ready": {"signal": "pane-text", "text": {"plan": 1}}}}}"#;

    #[test]
    fn a_pane_text_ready_gives_the_text_its_mode_shows_and_none_waits_on_nothing() {
        let d = scratch("ok");
        let m = map(&d, MAP);
        let ok = |h, mode| launch_ready(&m, h, mode);
        assert_eq!(
            ok("claude", "bypassPermissions"),
            Ok("bypass permissions on".into())
        );
        assert_eq!(ok("claude", "plan"), Ok("plan mode on".into()));
        assert_eq!(ok("claude", "acceptEdits"), Ok(String::new()));
        assert_eq!(ok("codex", "bypassPermissions"), Ok(String::new()));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn negative_control_every_shape_the_map_cannot_say_is_an_error_not_an_empty_ready() {
        let d = scratch("bad");
        let m = map(&d, MAP);
        for (h, why) in [
            ("gone", "no entry for it"),
            ("bare", "it states no ready"),
            ("loose", "it states no ready"),
            ("odd", "its ready signal is not pane-text or none"),
            ("mute", "its ready none names no why"),
            ("blank", "its ready none names no why"),
            ("texty", "its ready text is not an object of strings"),
            ("numeric", "its ready text is not an object of strings"),
        ] {
            assert_eq!(
                launch_ready(&m, h, "plan"),
                Err(format!("{why} (ready in {m})")),
                "{h}"
            );
        }
        let broken = map(&d, "{not json");
        assert_eq!(
            launch_ready(&broken, "claude", "plan"),
            Err(format!("the map cannot be read (ready in {broken})"))
        );
        let absent = d.join("absent.json").to_str().unwrap().to_string();
        assert_eq!(
            launch_ready(&absent, "claude", "plan"),
            Err(format!("the map cannot be read (ready in {absent})"))
        );
        let empty = map(&d, "");
        assert_eq!(
            launch_ready(&empty, "claude", "plan"),
            Err(format!("the map is empty (ready in {empty})"))
        );
        std::fs::remove_dir_all(d).unwrap();
    }
}
