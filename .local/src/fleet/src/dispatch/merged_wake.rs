//! A review item's PR that GitHub merged wakes the coordinators tracking it, whether or not its lander has
//! recorded the merge. reap reads each review item's PRs every pass (partial.rs snap); the first read of a
//! PR as MERGED writes one `pr-merged` chain event naming the item, its board row and the PR, which
//! coord-watch passes (it matches on id, item and pr). The lander's own `merged` event comes only after its
//! prove, go-live and store steps, or never when it died (#7727 merged 03:53Z, hc-2466 sat in
//! review at 04:29Z, and the coordinator of #6928 waited 36 minutes on it, ar-12697).
//!
//! `pr-merged/<slug>` in the dispatch dir holds the refs already announced, so a pass says each merge once.

use crate::queue::items::row_key;
use super::sys;
use crate::queue::itemevent::chain_recorded;
use fleet_base::json::{self, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// One merge to announce.
#[derive(Debug, PartialEq)]
pub(super) struct Merge {
    pub slug: String,
    pub project: String,
    pub title: String,
    pub row: String,
    pub pr: String,
}

fn marks_dir() -> PathBuf {
    sys::dir().join("pr-merged")
}

/// The refs of each review item `list` holds that `lines` ("<ref>\t<PR_STATE line>") read MERGED and
/// `told` (slug -> refs announced) lacks, in list order.
pub(super) fn pending(
    list: &str,
    lines: &[String],
    told: &HashMap<String, HashSet<String>>,
) -> Vec<Merge> {
    let merged: HashSet<&str> = lines
        .iter()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(_, st)| st.split(' ').next() == Some("MERGED"))
        .map(|(r, _)| r)
        .collect();
    let mut out = vec![];
    for it in list.lines().filter_map(json::parse) {
        if it.str_at("state") != "review" || !it.str_at("merged").is_empty() {
            continue;
        }
        let slug = it.str_at("slug");
        for pr in it.str_at("pr").split_whitespace() {
            if merged.contains(pr) && !told.get(slug).is_some_and(|t| t.contains(pr)) {
                out.push(Merge {
                    slug: slug.into(),
                    project: it.str_at("project").into(),
                    title: title(&it),
                    row: row_key(&it),
                    pr: pr.into(),
                });
            }
        }
    }
    out
}

fn title(it: &Value) -> String {
    let t = it.str_at("title");
    (if t.is_empty() { it.str_at("slug") } else { t }).to_string()
}

/// Announce each merge `lines` read that was not announced yet, and forget the items no longer in review.
pub(super) fn announce(list: &str, lines: &[String]) {
    let dir = marks_dir();
    let mut told: HashMap<String, HashSet<String>> = HashMap::new();
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let slug = e.file_name().to_string_lossy().into_owned();
        let body = std::fs::read_to_string(e.path()).unwrap_or_default();
        told.insert(slug, body.split_whitespace().map(String::from).collect());
    }
    let due = pending(list, lines, &told);
    let _ = std::fs::create_dir_all(&dir);
    for m in &due {
        // The mark follows a recorded event only: a refused or failed write is tried again next pass.
        if !chain_recorded(
            "dispatch",
            "pr-merged",
            &m.project,
            &m.title,
            &[
                ("--item", &m.slug),
                ("--id", &m.row),
                ("--pr", &m.pr),
                ("--by", sys::TOOL),
            ],
        ) {
            continue;
        }
        let t = told.entry(m.slug.clone()).or_default();
        t.insert(m.pr.clone());
        let mut refs: Vec<&String> = t.iter().collect();
        refs.sort();
        let body: Vec<&str> = refs.iter().map(|s| s.as_str()).collect();
        let mark = dir.join(&m.slug);
        agent_core::files::report_write(&mark, std::fs::write(&mark, body.join(" ")));
    }
    // An item out of review is done with: its marks go, so a requeued one is told again.
    let held: HashSet<String> = list
        .lines()
        .filter_map(json::parse)
        .filter(|it| it.str_at("state") == "review")
        .map(|it| it.str_at("slug").to_string())
        .collect();
    for slug in told.keys().filter(|s| !held.contains(*s)) {
        let _ = std::fs::remove_file(dir.join(slug));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"{"slug":"hc-2466","state":"review","pr":"o/r#7727","project":"home-config","title":"perf","row":"home-config:hc-2466"}
{"slug":"x","state":"review","pr":"o/r#1 o/r#2","project":"p"}
{"slug":"y","state":"running","pr":"o/r#3"}"#;

    fn lines(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_review_pr_read_merged_with_no_lander_record_is_announced_with_its_item_and_row() {
        let got = pending(
            LIST,
            &lines(&["o/r#7727\tMERGED abc", "o/r#1\tOPEN - abc PASS CLEAN"]),
            &HashMap::new(),
        );
        assert_eq!(
            got,
            vec![Merge {
                slug: "hc-2466".into(),
                project: "home-config".into(),
                title: "perf".into(),
                row: "hc-2466".into(),
                pr: "o/r#7727".into(),
            }]
        );
    }

    #[test]
    fn a_merge_already_told_or_on_an_item_not_in_review_is_not_announced_again() {
        let told = HashMap::from([(
            "hc-2466".to_string(),
            HashSet::from(["o/r#7727".to_string()]),
        )]);
        let l = lines(&["o/r#7727\tMERGED abc", "o/r#3\tMERGED abc"]);
        assert!(pending(LIST, &l, &told).is_empty());
    }

    #[test]
    fn each_merged_pr_of_an_item_parked_on_two_is_announced() {
        let l = lines(&["o/r#1\tMERGED a", "o/r#2\tMERGED b"]);
        let got = pending(LIST, &l, &HashMap::new());
        assert_eq!(
            got.iter().map(|m| m.pr.as_str()).collect::<Vec<_>>(),
            ["o/r#1", "o/r#2"]
        );
    }
}
