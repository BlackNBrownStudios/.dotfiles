//! The session registry, `~/.agent/sessions/<project>/sessions.jsonl`: what each session cost and
//! where its transcript is, once it has ended too.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The session registry's root, `~/.agent/sessions`.
pub fn registry() -> PathBuf {
    agent_core::store::path("sessions")
}

/// Each row of `<root>/<project>/sessions.jsonl`, which the Stop hook appends to, through `f`,
/// oldest first within a project; the count of lines skipped as not UTF-8 or not JSON. Each file
/// streams a row at a time: they total 20 MB, and holding each whole with all its rows parsed
/// cost agent-web 7 MB a project on every Sessions refresh (agent-web-bug-bash-1207).
fn each_registry_row(root: &Path, mut f: impl FnMut(Value)) -> usize {
    let files = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|d| std::fs::File::open(d.path().join("sessions.jsonl")).ok());
    let mut skipped = 0;
    for file in files {
        for line in crate::jsonl::lines(std::io::BufReader::new(file)).map_while(Result::ok) {
            if line.as_deref().is_some_and(|l| l.trim().is_empty()) {
                continue;
            }
            match line.and_then(|l| serde_json::from_str::<Value>(&l).ok()) {
                Some(v) => f(v),
                None => skipped += 1,
            }
        }
    }
    skipped
}

/// Each session's cost, a later row for a session replacing an earlier one, and the count of
/// registry lines skipped.
pub fn costs(root: &Path) -> (HashMap<String, f64>, usize) {
    let mut out = HashMap::new();
    let skipped = each_registry_row(root, |v| {
        if let (Some(id), Some(c)) = (v["session_id"].as_str(), v["cost_usd"].as_f64()) {
            out.insert(id.to_string(), c);
        }
    });
    (out, skipped)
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
    let mut last = None;
    each_registry_row(root, |v| {
        if v["session_id"] == session_id {
            if let Some(t) = v["transcript"].as_str() {
                last = Some(Recorded {
                    path: PathBuf::from(t),
                    host: v["host"].as_str().map(String::from),
                });
            }
        }
    });
    last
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
            (HashMap::from([("a".to_string(), 2.5)]), 2),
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
