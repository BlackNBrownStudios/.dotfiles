//! The adopt reads reap calls (plan P278): a parked partial's PRs, and the PR lines a reap reads at its start.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), the item on stdin where one is read:
//! partial-owned                   exit 0 when own_parked_pr owns the partial's open PR (partial_parked names its rest) (adopt.sh partial_owned)
//! partial-said [rest]             "<landed> merged as a partial", with `rest` the PRs still to land (adopt.sh partial_said)
//! partial-rest-merged --since S   the PRs the final landing waits on once every one merged after S; exit 1 otherwise (adopt.sh partial_rest_merged)
//! partial-rest-void               the PRs the final landing waits on when every one closed with no change left; exit 1 otherwise (adopt.sh partial_rest_void)
//! pr-live-line --fields F REF PROJECT        the PR_STATE line of one PR read live; exit 1 when the forge does not answer (adopt.sh pr_live_line)
//! pr-snap --jobs N --fields F                a queue list on stdin: "<ref>\t<PR_STATE line>" for each open PR a review item lists, N reads at once (adopt.sh reap_prs)

use super::brief::{partial_landed, partial_left};
use super::closers::pr_line;
use super::locks::partial_rest;
use super::op::{item, text_out, verdict, Ops};
use super::sys;
use fleet_base::call::need;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::sync::Mutex;

pub(crate) const OPS: &Ops = &[
    ("partial-owned", &[], 0, |c| Ok(verdict(owned(&item(c)?)))),
    ("partial-said", &[], 1, |c| {
        let rest = c.words.first().is_some_and(|w| w == "rest");
        Ok(text_out(&said(&item(c)?, rest)))
    }),
    ("partial-rest-merged", &["--since"], 0, |c| {
        let since = need(c, "--since")?;
        Ok(match rest_merged(&item(c)?, since) {
            Some(refs) => text_out(&refs),
            None => 1,
        })
    }),
    ("partial-rest-void", &[], 0, |c| {
        Ok(match rest_void(&item(c)?) {
            Some(refs) => text_out(&refs),
            None => 1,
        })
    }),
    ("pr-live-line", &["--fields"], 2, |c| {
        let (pr, project) = (c.word(0, "the PR")?, c.word(1, "the project")?);
        Ok(match pr_line(pr, project, need(c, "--fields")?, ".") {
            Ok(l) => text_out(&l),
            Err(rc) => rc,
        })
    }),
    ("pr-snap", &["--jobs", "--fields"], 0, |c| {
        let jobs = need(c, "--jobs")?.parse::<usize>().unwrap_or(8).max(1);
        let list = c.stdin_text()?;
        let out = snap(&list, jobs, need(c, "--fields")?);
        Ok(text_out(&out.join("\n")))
    }),
];

/// partial_owned: own_parked_pr owns this partial's open PR once `partial_parked` names the PRs it
/// waits on (an older stamp of the raw `pr:` also counts).
fn owned(it: &Value) -> bool {
    let rest = partial_rest(it);
    let parked = it.str_at("partial_parked");
    !rest.is_empty()
        && !parked.is_empty()
        && (parked == rest.join(" ") || parked == it.str_at("pr"))
}

/// partial_said: what reap's notes, rows and asks say a partial landed, with the part still to land.
fn said(it: &Value, rest: bool) -> String {
    let landed = partial_landed(it).join(" ");
    let left = if rest {
        partial_left(it).join(" ")
    } else {
        String::new()
    };
    let landed = if landed.is_empty() { "a PR" } else { &landed };
    let tail = if left.is_empty() {
        String::new()
    } else {
        format!(", {left} still to land")
    };
    format!("{landed} merged as a partial{tail}")
}

/// partial_rest_merged: the refs the final landing waits on, space-joined, once each has merged and
/// the last merged after `since` (the stamp of the park, so a merge acted on never sends it back twice).
fn rest_merged(it: &Value, since: &str) -> Option<String> {
    let since = clock::epoch(since)?;
    let project = it.str_at("project");
    let refs = partial_rest(it);
    if refs.is_empty() {
        return None;
    }
    let mut last = 0;
    for r in &refs {
        if !sys::is_repo_ref(r) {
            return None;
        }
        let dir = sys::pr_dir(r, project);
        let pick = r#"[.state, (.mergedAt // "-")] | join(" ")"#;
        let view = sys::forge_pr(&["view", r, &dir, "state,mergedAt", pick], true);
        if !view.ok() {
            return None;
        }
        let (st, at) = view.out.trim_end().split_once(' ')?;
        if st != "MERGED" || !at.starts_with(|ch: char| ch.is_ascii_digit()) {
            return None;
        }
        last = last.max(clock::epoch(at)?);
    }
    (last > since).then(|| refs.join(" "))
}

/// partial_rest_void: the refs the final landing waits on, space-joined, once every one closed unmerged
/// with nothing left to land: no changed file, no added or deleted line. A changed file with no line
/// change (a binary asset) is still a change (ar-10147).
fn rest_void(it: &Value) -> Option<String> {
    let project = it.str_at("project");
    let refs = partial_rest(it);
    if refs.is_empty() {
        return None;
    }
    for r in &refs {
        if !sys::is_repo_ref(r) {
            return None;
        }
        let dir = sys::pr_dir(r, project);
        let pick = r#"[.state, (.changedFiles // "-"), (.additions // "-"), (.deletions // "-")] | map(tostring) | join(" ")"#;
        let fields = "state,changedFiles,additions,deletions";
        let view = sys::forge_pr(&["view", r, &dir, fields, pick], true);
        if !view.ok() || view.out.trim_end() != "CLOSED 0 0 0" {
            return None;
        }
    }
    Some(refs.join(" "))
}

/// The PRs a snap reads, each once with its project: every `owner/repo#N` a review item's `pr:` lists, no `merged:`.
/// An item parked on two PRs has both read, as settle_item and own_first_open each read its refs (ar-11430).
fn snap_refs(list: &str) -> Vec<(String, String)> {
    let mut refs: Vec<(String, String)> = vec![];
    for row in list.lines().filter_map(json::parse) {
        if row.str_at("state") != "review" || !row.str_at("merged").is_empty() {
            continue;
        }
        for pr in row.str_at("pr").split_whitespace() {
            let ok = sys::is_repo_ref(pr)
                && pr
                    .rsplit_once('#')
                    .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if ok && !refs.iter().any(|(r, _)| r == pr) {
                refs.push((pr.to_string(), row.str_at("project").to_string()));
            }
        }
    }
    refs
}

/// reap_prs: each PR a review item lists (owner/repo#N, no `merged:`), read once, `jobs` at once.
/// An open PR whose mergeable reads UNKNOWN (the forge recomputing after a push to its base) is left out,
/// so its item reads live (ar-9893).
fn snap(list: &str, jobs: usize, fields: &str) -> Vec<String> {
    let refs = snap_refs(list);
    let todo = Mutex::new(refs.iter().enumerate());
    let done = Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..jobs.min(refs.len()) {
            s.spawn(|| loop {
                let next = todo.lock().unwrap().next();
                let Some((i, (pr, project))) = next else {
                    break;
                };
                let Ok(l) = pr_line(pr, project, fields, ".") else {
                    continue;
                };
                if l.is_empty() || unknown(&l) {
                    continue;
                }
                done.lock().unwrap().push((i, format!("{pr}\t{l}")));
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort();
    done.into_iter().map(|(_, l)| l).collect()
}

/// `^OPEN( [^ ]+){3} UNKNOWN( |$)`: an open PR whose fifth word is UNKNOWN.
fn unknown(l: &str) -> bool {
    let w: Vec<&str> = l.split(' ').collect();
    w.first() == Some(&"OPEN") && w.get(4) == Some(&"UNKNOWN")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    #[test]
    fn a_partial_is_owned_once_its_park_names_the_rest() {
        let it = v(r#"{"pr":"o/r#1 o/r#2","landed_by":"s=o/r#1","partial_parked":"o/r#2"}"#);
        assert!(owned(&it));
        assert!(!owned(&v(r#"{"pr":"o/r#1 o/r#2","landed_by":"s=o/r#1"}"#)));
        assert!(!owned(&v(
            r#"{"pr":"o/r#1 o/r#2","partial_parked":"o/r#9"}"#
        )));
    }

    #[test]
    fn a_partial_says_what_merged_and_what_is_left() {
        let it = v(r#"{"pr":"o/r#1 o/r#2","merged":"a","landed_by":"s=o/r#1"}"#);
        assert_eq!(said(&it, false), "o/r#1 merged as a partial");
        assert_eq!(
            said(&it, true),
            "o/r#1 merged as a partial, o/r#2 still to land"
        );
        assert_eq!(said(&v("{}"), false), "a PR merged as a partial");
    }

    #[test]
    fn a_snap_reads_each_unmerged_pr_a_review_item_lists_once() {
        let list = r#"{"state":"review","pr":"o/r#1","project":"p"}
{"state":"review","pr":"o/r#1","project":"p"}
{"state":"review","pr":"o/r#2","merged":"abc","project":"p"}
{"state":"running","pr":"o/r#3","project":"p"}
{"state":"review","pr":"o/r#4 o/r#5","project":"p"}
{"state":"review","project":"p"}
{"state":"review","pr":"o/r#6"}"#;
        let want = [
            ("o/r#1", "p"),
            ("o/r#4", "p"),
            ("o/r#5", "p"),
            ("o/r#6", ""),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()));
        assert_eq!(snap_refs(list), want);
    }

    #[test]
    fn an_open_pr_with_an_unknown_mergeable_is_not_snapped() {
        assert!(unknown("OPEN - abc PASS UNKNOWN"));
        assert!(!unknown("OPEN - abc PASS MERGEABLE"));
        assert!(!unknown("MERGED abc - - UNKNOWN"));
    }
}
