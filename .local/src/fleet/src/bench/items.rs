//! What the skills and landed reports (and the models report after them) read of a done queue
//! item: its session ids, the PRs it names, and what the outcome rows of its sessions say of
//! those PRs. fleet-bench's JQ_LIB `sids`, `prkeys`, `itemkey`, `landed`, `rated` and `ep`, and
//! core.sh's outcomes_by_session, as one home.

use super::outcomes;
use crate::clock;
use crate::json::{self, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// The newest outcome row of each session, as the store folds them.
pub struct Outcomes(BTreeMap<String, String>);

impl Outcomes {
    /// The store in `dir`; a store that cannot be read fails.
    pub fn load(dir: &Path) -> Result<Outcomes, String> {
        let files = outcomes::files(dir)?;
        Ok(Outcomes(outcomes::newest(&files, None)?))
    }

    /// The session's row (`$o[sid] // empty`), `None` when it has none.
    pub fn get(&self, sid: &str) -> Option<Value> {
        self.0.get(sid).and_then(|t| json::parse(t))
    }
}

/// An item's session ids: `(.sessions // "") | split(" ") | map(select(. != ""))`.
pub fn sids(item: &Value) -> Vec<&str> {
    item.at("sessions")
        .as_str()
        .unwrap_or("")
        .split(' ')
        .filter(|s| !s.is_empty())
        .collect()
}

/// `.outcome == "landed"`, the outcome agent-queue stamps on a done item.
pub fn landed(item: &Value) -> bool {
    item.at("outcome").as_str() == Some("landed")
}

/// What a landed rate is over: `.outcome | IN("landed", "no-pr", "failed")`.
pub fn rated(item: &Value) -> bool {
    matches!(
        item.at("outcome").as_str(),
        Some("landed" | "no-pr" | "failed")
    )
}

/// `ep` on a queue or gh time: its epoch, `None` for null, "" or text it cannot read. The first
/// `.digits` is cut before `fromdateiso8601` reads it.
pub fn ep(v: &Value) -> Option<i64> {
    let s = v.as_str().filter(|s| !s.is_empty())?;
    let b = s.as_bytes();
    let dot = (0..b.len().saturating_sub(1)).find(|&i| b[i] == b'.' && b[i + 1].is_ascii_digit());
    let cut = match dot {
        Some(i) => {
            let end = b[i + 1..]
                .iter()
                .position(|c| !c.is_ascii_digit())
                .map_or(s.len(), |n| i + 1 + n);
            format!("{}{}", &s[..i], &s[end..])
        }
        None => s.to_string(),
    };
    clock::from_utc_iso(&cut).ok()
}

fn class(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
}

/// The end of the run of `[a-z0-9_.-]` that starts at `i`.
fn run(b: &[u8], i: usize) -> usize {
    i + b[i..].iter().take_while(|&&c| class(c)).count()
}

/// `([a-z0-9_.-]+/[a-z0-9_.-]+)(?:#|/pulls?/)([0-9]+)` at `i`: where it ends, with its two groups.
fn pr_at(b: &[u8], i: usize) -> Option<(usize, &[u8], &[u8])> {
    let a = run(b, i);
    if a == i || b.get(a) != Some(&b'/') {
        return None;
    }
    let r = run(b, a + 1);
    if r == a + 1 {
        return None;
    }
    let after = &b[r..];
    let skip = if after.first() == Some(&b'#') {
        1
    } else if after.starts_with(b"/pull/") {
        6
    } else if after.starts_with(b"/pulls/") {
        7
    } else {
        return None;
    };
    let n = r + skip;
    let end = n + b[n..].iter().take_while(|c| c.is_ascii_digit()).count();
    (end > n).then_some((end, &b[i..r], &b[n..end]))
}

/// A PR key (`owner/repo#N`) under one canonical slug: its repo lowercased, then mapped by
/// `moved` (ci_moved: lowercase old slug -> the slug GitHub answers) and lowercased, so a PR
/// recorded under two slugs of a moved repo is one key (kpi.sh's `canon`, ar-9451).
pub fn canon(key: &str, moved: &Value) -> String {
    let (repo, rest) = key.split_at(key.find('#').unwrap_or(key.len()));
    let repo = repo.to_lowercase();
    let repo = moved.at(&repo).as_str().map_or(repo, str::to_lowercase);
    format!("{repo}{rest}")
}

/// Every PR an item names (`pr` and `prs`, owner/repo#N or a pull URL), as lowercase
/// `owner/repo#N`. A bare number names no repo, so it credits nothing: PR numbers repeat.
pub fn prkeys(item: &Value) -> Vec<String> {
    let text = [item.at("pr"), item.at("prs")]
        .iter()
        .filter_map(|v| v.as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let b = text.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match pr_at(b, i) {
            Some((end, repo, num)) => {
                out.push(format!(
                    "{}#{}",
                    String::from_utf8_lossy(repo),
                    String::from_utf8_lossy(num)
                ));
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

/// The lowercase `owner/repo#N` a PR entry of an outcome row names: the last two parts of its
/// repo (a Forgejo repo also carries its host) and its number.
pub fn itemkey(pr: &Value) -> String {
    let repo = match pr.at("repo") {
        Value::Str(s) if pr.at("repo").truthy() => s.as_str(),
        _ => "",
    };
    let parts: Vec<&str> = repo.split('/').collect();
    let tail = &parts[parts.len().saturating_sub(2)..];
    format!(
        "{}#{}",
        tail.join("/").to_ascii_lowercase(),
        pr.at("number").text()
    )
}

/// Whether any PR entry says it was reverted and is one the item names.
pub fn reverted<'a>(prs: impl IntoIterator<Item = &'a Value>, pk: &[String]) -> bool {
    prs.into_iter()
        .any(|p| p.at("reverted") == &Value::Bool(true) && pk.contains(&itemkey(p)))
}

/// The queue's items as objects: jq reads `null` as an item with no fields, and fails on any
/// other value, as it fails on `.outcome` of a string.
pub fn objects(items: &[Value]) -> Result<Vec<&Value>, String> {
    items
        .iter()
        .map(|v| match v {
            Value::Obj(_) | Value::Null => Ok(v),
            _ => Err("the queue holds an item that is not an object".to_string()),
        })
        .collect()
}

/// The reds each item was queued for, by item slug: `{slug: outcome}` of the rows
/// `fleet-bench reds` printed, cleanup holds left out. A later row for a slug wins.
pub fn reds_by_slug(rows: &[Value]) -> HashMap<String, Value> {
    rows.iter()
        .filter(|r| {
            matches!(r, Value::Obj(_)) && r.at("slug").truthy() && !r.at("cleanup").truthy()
        })
        .map(|r| (r.at("slug").text(), r.at("outcome").clone()))
        .collect()
}

/// `.outcome` of a red's row is one of the two that say it is red still.
pub fn red_again(outcome: &Value) -> bool {
    matches!(outcome.as_str(), Some("still red" | "came back"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn prkeys_are_the_lowercase_prs_an_item_names_and_a_bare_number_names_none() {
        for (item, want) in [
            (r#"{"pr":"O/R#12"}"#, vec!["o/r#12"]),
            (
                r#"{"pr":"o/r#1","prs":"https://github.com/A-b/c.d/pull/7 x/y/pulls/8"}"#,
                vec!["o/r#1", "a-b/c.d#7", "x/y#8"],
            ),
            (r#"{"pr":"12"}"#, vec![]),
            (r#"{"pr":12,"prs":"o/r#"}"#, vec![]),
            (r#"{}"#, vec![]),
            (r#"{"pr":"codeberg.org/o/r#3"}"#, vec!["o/r#3"]),
        ] {
            assert_eq!(prkeys(&v(item)), want, "{item}");
        }
    }

    #[test]
    fn itemkey_keeps_the_last_two_parts_of_the_repo() {
        assert_eq!(itemkey(&v(r#"{"repo":"O/R","number":3}"#)), "o/r#3");
        assert_eq!(
            itemkey(&v(r#"{"repo":"host.org/O/R","number":3}"#)),
            "o/r#3"
        );
        assert_eq!(itemkey(&v(r#"{"repo":"R"}"#)), "r#null");
        assert_eq!(itemkey(&v(r#"{"number":3}"#)), "#3");
    }

    #[test]
    fn sessions_split_on_a_space_and_an_empty_name_is_none() {
        assert_eq!(sids(&v(r#"{"sessions":"a  b "}"#)), ["a", "b"]);
        assert!(sids(&v(r#"{}"#)).is_empty());
    }

    #[test]
    fn reverted_needs_the_flag_true_and_a_pr_the_item_names() {
        let prs = [
            v(r#"{"repo":"o/r","number":3,"reverted":true}"#),
            v(r#"{"repo":"o/r","number":4,"reverted":"yes"}"#),
        ];
        assert!(reverted(&prs, &["o/r#3".to_string()]));
        assert!(!reverted(&prs, &["o/r#4".to_string()]));
        assert!(!reverted(&prs, &[]));
    }

    #[test]
    fn ep_reads_a_queue_time_and_nothing_else() {
        assert_eq!(ep(&v(r#""2026-12-08T12:52:07.123Z""#)), Some(1_796_734_327));
        assert_eq!(ep(&v(r#""""#)), None);
        assert_eq!(ep(&Value::Null), None);
        assert_eq!(ep(&v(r#""soon""#)), None);
        assert_eq!(ep(&v(r#""2026-12-08T12:52:07.5Z""#)), Some(1_796_734_327));
        assert_eq!(ep(&v(r#""2026.12.08T12:52:07.5Z""#)), None);
    }
}
