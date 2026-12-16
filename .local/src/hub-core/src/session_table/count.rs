//! The one session count: `fleet-sessions`' state document, every host, less the fleet's own
//! (the shepherd, NIGHTLY, SHARED). The Sessions card, the Infra SESSIONS tile, `hub-figure` and
//! the MQTT sessions entity all read their number from here or from a card built over the same
//! rows, so no surface counts panes, processes or a Prometheus gauge itself.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use super::{is_machine, runs_on, silent_hosts};

/// What the state document holds, counted.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Count {
    /// Live sessions on every host that answered, the fleet's own left out.
    pub total: usize,
    /// `total` by fleet-sessions bucket (a session with none is in `total` only).
    pub by_bucket: BTreeMap<String, usize>,
    /// `total` by host: `local` for this machine, else the worker's name.
    pub by_host: BTreeMap<String, usize>,
    /// Hosts the pass could not read (the document's `silent`): their sessions are in no figure
    /// above, so a reader says so rather than show a smaller number as the whole.
    #[serde(rename = "unread")]
    pub unread_hosts: Vec<String>,
}

impl Count {
    /// Sessions in one bucket, 0 when none is.
    pub fn bucket(&self, name: &str) -> usize {
        self.by_bucket.get(name).copied().unwrap_or(0)
    }
}

/// The SESSIONS tile's value and detail for a count, or its no-data text when the document could
/// not be read (`None`): `working/total`, and the hosts the pass could not read named.
pub fn tile_text(count: Option<&Count>) -> (String, String) {
    let Some(c) = count else {
        return ("?/?".to_string(), "state.json not read".to_string());
    };
    let unread = if c.unread_hosts.is_empty() {
        String::new()
    } else {
        format!(", {} not read", c.unread_hosts.join(", "))
    };
    (
        format!("{}/{}", c.bucket("WORKING"), c.total),
        format!("working, {} need you{unread}", c.bucket("NEEDS")),
    )
}

/// Count the sessions of a state document (`state.json`'s parsed text). A document with no
/// `sessions` array counts none: the caller decides whether that is unreadable.
pub fn count(doc: &Value) -> Count {
    let mut out = Count {
        unread_hosts: silent_hosts(doc),
        ..Count::default()
    };
    for s in doc["sessions"].as_array().into_iter().flatten() {
        if is_machine(s) {
            continue;
        }
        out.total += 1;
        // A session with no bucket is in `total` and in no bucket: no word is made up for it.
        if let Some(bucket) = s["bucket"].as_str() {
            *out.by_bucket.entry(bucket.to_string()).or_default() += 1;
        }
        let host = runs_on(s["host"].as_str().unwrap_or(""));
        *out.by_host.entry(host).or_default() += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc() -> Value {
        json!({
            "sessions": [
                {"target": "hub/a:1", "bucket": "WORKING", "host": null},
                {"target": "hub/b:1", "bucket": "NEEDS"},
                {"target": "razer@hub/c:1", "bucket": "WORKING", "host": "razer-laptop"},
                {"target": "razer@hub/d:1", "bucket": "STALLED", "host": "razer-laptop"},
                {"target": "mini@hub/e:1", "bucket": "NEEDS", "host": "mini"},
                {"target": "hub/shep:1", "bucket": "WORKING", "labels": ["shepherd"]},
                {"target": "hub/n:1", "bucket": "NIGHTLY"},
                {"target": "hub/s:1", "bucket": "SHARED"},
            ],
            "silent": [{"host": "asus", "why": "did not answer"}],
        })
    }

    #[test]
    fn counts_every_host_less_the_fleets_own_and_names_the_unread_one() {
        let c = count(&doc());
        assert_eq!(c.total, 5);
        assert_eq!(c.by_host["local"], 2);
        assert_eq!(c.by_host["razer-laptop"], 2);
        assert_eq!(c.by_host["mini"], 1);
        assert_eq!(c.by_host.values().sum::<usize>(), c.total);
        assert_eq!(
            (c.bucket("WORKING"), c.bucket("NEEDS"), c.bucket("STALLED")),
            (2, 2, 1)
        );
        assert_eq!(c.bucket("DONE"), 0);
        // asus did not answer: named, and in no per-host figure.
        assert_eq!(c.unread_hosts, ["asus"]);
        assert!(!c.by_host.contains_key("asus"));
    }

    #[test]
    fn a_document_with_no_sessions_counts_none_and_an_unnamed_silent_host_reads_question_mark() {
        assert_eq!(count(&json!({})), Count::default());
        assert_eq!(
            count(&json!({"sessions": [], "silent": [{"why": "x"}]})).unread_hosts,
            ["?"]
        );
    }
}
