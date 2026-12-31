//! The human-only table of capabilities.md (its `## The human's` section), for the Rust readers:
//! agent-ask's `capability-keys` verb and its post check, and `agent-core capabilities`, which
//! `.local/lib/capabilities.sh`'s wrappers call for fleet-dispatch's judge. A key means the act its row
//! names, not whatever its name suggests (ar-7495).

use std::path::Path;

/// The exit status of `notes ptask <p> owner <id> human` when its human door refuses a session's move
/// for want of a key of this table, so a caller tells that from any other failure: fleet-dispatch's
/// decision sheet then asks the human for the key instead of offering the same move again (ar-12358).
pub const NO_KEY_EXIT: i32 = 4; // mechanism: a protocol code between two tools, no operator choice

/// Each row of the table in `doc` as `(key, action)`, in order; none when `doc` cannot be read.
pub fn acts(doc: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(doc)
        .map(|t| acts_in(&t))
        .unwrap_or_default()
}

/// The keys of that table, in order.
pub fn keys(doc: &Path) -> Vec<String> {
    acts(doc).into_iter().map(|(k, _)| k).collect()
}

fn acts_in(text: &str) -> Vec<(String, String)> {
    let mut on = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with("## ") {
            on = line.starts_with("## The human");
            continue;
        }
        if !on {
            continue;
        }
        let mut cols = line.split('|').skip(1);
        let (Some(cell), act) = (cols.next(), cols.next()) else {
            continue;
        };
        let key = cell.trim_matches(' ');
        let key = match key.strip_prefix('`').and_then(|k| k.strip_suffix('`')) {
            Some(k)
                if !k.is_empty()
                    && k.bytes()
                        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-')) =>
            {
                k
            }
            _ => continue,
        };
        out.push((
            key.to_string(),
            act.unwrap_or("").trim_matches(' ').to_string(),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_the_human_table_rows_with_a_key() {
        let doc = "\
## Agents
| `run-tests` | the agent's |
## The human's
| Key | Act |
|---|---|
| `store-credential` |  add a secret to rbw  |
| ` sign-in ` | sign in |
| `Bad_Key` | no |
### Sub
| `deploy-ok` | approve |
## Later
| `after` | no |
";
        let got = acts_in(doc);
        assert_eq!(
            got,
            [
                ("store-credential".into(), "add a secret to rbw".into()),
                ("deploy-ok".into(), "approve".into()),
            ]
        );
    }

    #[test]
    fn an_unreadable_doc_has_no_keys() {
        assert!(keys(Path::new("/nonexistent/capabilities.md")).is_empty());
    }

    #[test]
    fn the_shipped_doc_has_keys() {
        let doc = concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/capabilities.md");
        assert!(!keys(Path::new(doc)).is_empty());
    }
}
