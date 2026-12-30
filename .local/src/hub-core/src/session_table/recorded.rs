//! The session registry, `~/.agent/sessions/<project>/sessions.jsonl`: what each session cost and
//! where its transcript is, once it has ended too.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use fleet_tools::json::Value;
use fleet_tools::session_registry::file;

/// The session registry's root, `~/.agent/sessions`.
pub fn registry() -> PathBuf {
    agent_core::store::path("sessions")
}

/// Each session's cost, from its newest row that has one, the count of registry lines skipped, and
/// why each registry file that did not read failed.
pub fn costs(root: &Path) -> (HashMap<String, f64>, usize, Vec<String>) {
    let read = file::newest(root, |_| true, |r| r.at("cost_usd").as_f64());
    (read.rows.into_iter().collect(), read.skipped, read.unread)
}

/// Where the registry says a session's transcript is: a path on the disk of the host that wrote it.
#[derive(Debug, PartialEq)]
pub struct Recorded {
    pub path: PathBuf,
    /// The host the session ran on, None on a row from before the registry kept it.
    pub host: Option<String>,
}

/// The transcript the registry names for a session: once a session has ended no other store does.
pub fn transcript(root: &Path, session_id: &str) -> Option<Recorded> {
    let needle = format!("\"session_id\":\"{session_id}\"");
    let recorded = |r: Value| {
        Some(Recorded {
            path: PathBuf::from(r.at("transcript").as_str()?),
            host: r.at("host").as_str().map(String::from),
        })
    };
    file::newest(root, |l| l.contains(&needle), recorded)
        .rows
        .remove(session_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_keeps_a_sessions_last_cost() {
        let dir = std::env::temp_dir().join(format!("hub-costs-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("p")).unwrap();
        std::fs::write(
            dir.join("p/sessions.jsonl"),
            b"{\"session_id\":\"a\",\"cost_usd\":1.0}\nnot json\n\xff\n\n{\"session_id\":\"a\",\"cost_usd\":2.5}\n{\"session_id\":\"b\"}\n",
        )
        .unwrap();
        let c = costs(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            c,
            (HashMap::from([("a".to_string(), 2.5)]), 2, vec![]),
            "a line not JSON or not UTF-8 is skipped and counted, and the rows after it still read"
        );
    }

    #[test]
    fn the_registry_names_a_sessions_last_transcript_and_its_host() {
        let dir = std::env::temp_dir().join(format!("hub-transcript-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("p")).unwrap();
        std::fs::write(
            dir.join("p/sessions.jsonl"),
            concat!(
                "{\"session_id\":\"a\",\"transcript\":\"/t/old\",\"host\":\"h1\"}\n",
                "{\"session_id\":\"a\",\"transcript\":\"/t/new\",\"host\":\"h2\"}\n",
                "{\"session_id\":\"b\"}\n",
                "{\"session_id\":\"c\",\"transcript\":\"/t/c\"}\n",
            ),
        )
        .unwrap();
        let [a, b, c] = ["a", "b", "c"].map(|id| transcript(&dir, id));
        std::fs::remove_dir_all(&dir).unwrap();
        let at = |path: &str, host: Option<&str>| {
            Some(Recorded {
                path: path.into(),
                host: host.map(String::from),
            })
        };
        assert_eq!(a, at("/t/new", Some("h2")));
        assert_eq!(b, None);
        assert_eq!(c, at("/t/c", None), "an old row names no host");
    }
}
