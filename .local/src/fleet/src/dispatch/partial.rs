//! The adopt reads reap calls (plan P278): a parked partial's PRs, and the PR lines a reap reads at its start.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), the item on stdin where one is read:
//! partial-owned                   exit 0 when own_parked_pr owns the partial's open PR (partial_parked names its rest) (adopt.sh partial_owned)
//! partial-said [rest]             "<landed> merged as a partial", with `rest` the PRs still to land (adopt.sh partial_said)
//! partial-rest-merged --since S   the PRs the final landing waits on once every one merged after S; exit 1 otherwise (adopt.sh partial_rest_merged)
//! partial-rest-void               the PRs the final landing waits on when every one closed with no change left; exit 1 otherwise (adopt.sh partial_rest_void)
//! pr-snap --jobs N --fields F                a queue list on stdin: "<ref>\t<PR_STATE line>" for each open PR a review item lists, N reads at once (adopt.sh reap_prs)

use super::brief::{partial_landed, partial_left};
use super::closers::{ci_line, pr_line};
use super::locks::partial_rest;
use super::op::{item, text_out, verdict, Ops};
use super::sys;
use fleet_base::call::need;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, HashMap};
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
    ("pr-snap", &["--jobs", "--fields"], 0, |c| {
        let jobs = need(c, "--jobs")?.parse::<usize>().unwrap_or(8).max(1);
        let list = c.stdin_text()?;
        let out = snap(&list, jobs, need(c, "--fields")?);
        Ok(text_out(&out.join("\n")))
    }),
];

/// partial_owned: own_parked_pr owns this partial's open PR once `partial_parked` names the PRs it
/// waits on (an older stamp of the raw `pr:` also counts).
pub(super) fn owned(it: &Value) -> bool {
    let rest = partial_rest(it);
    let parked = it.str_at("partial_parked");
    !rest.is_empty()
        && !parked.is_empty()
        && (parked == rest.join(" ") || parked == it.str_at("pr"))
}

/// partial_said: what reap's notes, rows and asks say a partial landed, with the part still to land.
pub(super) fn said(it: &Value, rest: bool) -> String {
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
pub(super) fn rest_merged(it: &Value, since: &str) -> Option<String> {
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
pub(super) fn rest_void(it: &Value) -> Option<String> {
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

/// The open PRs of REPO by ref, each its JSON; none when the list could not be read or the repo is not GitHub's.
fn open_prs(repo: &str, project: &str, fields: &str) -> HashMap<String, Value> {
    let dir = sys::pr_dir(&format!("{repo}#0"), project);
    let r = sys::forge_pr(&["open", repo, &dir, fields], true);
    r.out
        .lines()
        .filter_map(json::parse)
        .filter_map(|v| Some((format!("{repo}#{}", v.get("number")?.to_json()), v)))
        .collect()
}

/// The refs one list per repo answers, each with its PR's JSON: a read per PR was the top caller
/// on the App's secondary limit, 2,224 reads in 2 hours (ar-13061). A list asks GitHub to work
/// out each UNKNOWN mergeable, so a repo with two or more left is listed once more. A repo with one ref,
/// a PR not open, and one still UNKNOWN are left to their own read.
fn listed(refs: &[(String, String)], fields: &str) -> HashMap<String, String> {
    let mut repos: BTreeMap<&str, Vec<&(String, String)>> = BTreeMap::new();
    for r in refs {
        repos.entry(sys::split_ref(&r.0).0).or_default().push(r);
    }
    let mut out = HashMap::new();
    for (repo, prs) in repos.into_iter().filter(|(_, prs)| prs.len() > 1) {
        let asked = |open: &HashMap<String, Value>| {
            let un = |v: &&Value| v.str_at("mergeable") == "UNKNOWN";
            prs.iter()
                .filter_map(|(r, _)| open.get(r))
                .filter(un)
                .count()
        };
        let mut open = open_prs(repo, &prs[0].1, fields);
        if asked(&open) > 1 {
            open.extend(open_prs(repo, &prs[0].1, fields));
        }
        for (r, _) in &prs {
            if let Some(v) = open.get(r).filter(|v| v.str_at("mergeable") != "UNKNOWN") {
                out.insert(r.clone(), v.to_json());
            }
        }
    }
    out
}

/// reap_prs: each PR a review item lists (owner/repo#N, no `merged:`), read once: from its repo's list
/// ([`listed`]), else on its own, `jobs` at once.
/// An open PR whose mergeable reads UNKNOWN (the forge recomputing after a push to its base) is left out,
/// so its item reads live (ar-9893).
pub(super) fn snap(list: &str, jobs: usize, fields: &str) -> Vec<String> {
    let refs = snap_refs(list);
    let listed = listed(&refs, fields);
    let todo = Mutex::new(refs.iter().enumerate());
    let done = Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..jobs.min(refs.len()) {
            s.spawn(|| loop {
                let next = todo.lock().expect("no holder of this lock panics").next();
                let Some((i, (pr, project))) = next else {
                    break;
                };
                let line = match listed.get(pr) {
                    Some(v) => ci_line(v),
                    None => pr_line(pr, project, fields, "."),
                };
                let Ok(l) = line else {
                    continue;
                };
                if l.is_empty() || unknown(&l) {
                    continue;
                }
                done.lock()
                    .expect("no holder of this lock panics")
                    .push((i, format!("{pr}\t{l}")));
            });
        }
    });
    let mut done = done.into_inner().expect("no holder of this lock panics");
    done.sort();
    let lines: Vec<String> = done.into_iter().map(|(_, l)| l).collect();
    super::merged_wake::announce(list, &lines);
    lines
}

/// `^OPEN( [^ ]+){3} UNKNOWN( |$)`: an open PR whose fifth word is UNKNOWN.
fn unknown(l: &str) -> bool {
    let w: Vec<&str> = l.split(' ').collect();
    w.first() == Some(&"OPEN") && w.get(4) == Some(&"UNKNOWN")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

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

    const FIELDS: &str = "state,mergeable";

    fn row(n: u32, m: &str) -> String {
        format!(r#"{{"number":{n},"state":"OPEN","mergeable":"{m}"}}"#)
    }

    fn refs(of: &[&str]) -> Vec<(String, String)> {
        of.iter().map(|r| (r.to_string(), String::new())).collect()
    }

    #[test]
    fn one_list_answers_every_open_pr_of_a_repo() {
        let s = Script::new();
        s.ok("forge dir ", "");
        let rows = [
            row(1, "MERGEABLE"),
            row(2, "CONFLICTING"),
            row(9, "MERGEABLE"),
        ]
        .join("\n");
        s.ok("forge open o/r ", &rows);
        let got = listed(&refs(&["o/r#1", "o/r#2", "o/r#3", "o/lone#4"]), FIELDS);
        let mut keys: Vec<&str> = got.keys().map(String::as_str).collect();
        keys.sort();
        // #3 is not open and o/lone has one ref: each keeps its own read. #9 is no item's.
        assert_eq!(keys, ["o/r#1", "o/r#2"]);
        assert_eq!(s.count("forge open "), 1, "{:?}", s.log());
        assert_eq!(s.count("forge view "), 0, "{:?}", s.log());
    }

    #[test]
    fn a_list_with_unknowns_is_read_once_more_and_no_further() {
        let s = Script::new();
        s.ok("forge dir ", "");
        let rows = [row(1, "UNKNOWN"), row(2, "UNKNOWN"), row(3, "MERGEABLE")].join("\n");
        s.ok("forge open o/r ", &rows);
        let got = listed(&refs(&["o/r#1", "o/r#2", "o/r#3"]), FIELDS);
        assert_eq!(got.keys().collect::<Vec<_>>(), ["o/r#3"]);
        assert_eq!(s.count("forge open "), 2, "{:?}", s.log());
    }

    #[test]
    fn a_list_that_fails_leaves_each_pr_to_its_own_read() {
        let s = Script::new();
        s.ok("forge dir ", "");
        s.on("forge open o/r ", 1, "", "HTTP 502\n");
        assert!(listed(&refs(&["o/r#1", "o/r#2"]), FIELDS).is_empty());
        assert_eq!(s.count("forge open "), 1, "{:?}", s.log());
    }

    #[test]
    fn an_open_pr_with_an_unknown_mergeable_is_not_snapped() {
        assert!(unknown("OPEN - abc PASS UNKNOWN"));
        assert!(!unknown("OPEN - abc PASS MERGEABLE"));
        assert!(!unknown("MERGED abc - - UNKNOWN"));
    }

    #[test]
    fn the_rest_of_a_partial_is_void_only_when_each_pr_closed_with_no_diff() {
        let void = |it: &str, rc: i32, view: &str| {
            let s = Script::new();
            s.ok("agent-core forge dir", "")
                .on("agent-core forge view", rc, view, "");
            rest_void(&v(it))
        };
        let it = r#"{"project":"p","pr":"o/r#1 o/r#2 o/r#3","landed_by":"s=o/r#1"}"#;
        assert_eq!(
            void(it, 0, "CLOSED 0 0 0\n").as_deref(),
            Some("o/r#2 o/r#3")
        );
        // NEGATIVE CONTROL: a diff, a PR still open, one not read, a ref that names no repo and no rest at all
        assert_eq!(void(it, 0, "CLOSED 2 5 0\n"), None);
        assert_eq!(void(it, 0, "OPEN 0 0 0\n"), None);
        assert_eq!(void(it, 1, "CLOSED 0 0 0\n"), None);
        let bare = r#"{"project":"p","pr":"o/r#1 #2","landed_by":"s=o/r#1"}"#;
        assert_eq!(void(bare, 0, "CLOSED 0 0 0\n"), None);
        let whole = r#"{"project":"p","pr":"o/r#1","landed_by":"s=o/r#1"}"#;
        assert_eq!(void(whole, 0, "CLOSED 0 0 0\n"), None);
    }

    #[test]
    fn one_pr_of_the_rest_with_a_diff_keeps_the_whole_partial() {
        let s = Script::new();
        s.ok("agent-core forge dir", "")
            .ok("agent-core forge view o/r#2", "CLOSED 0 0 0\n")
            .ok("agent-core forge view o/r#3", "CLOSED 1 9 0\n");
        let it = v(r#"{"project":"p","pr":"o/r#1 o/r#2 o/r#3","landed_by":"s=o/r#1"}"#);
        assert_eq!(rest_void(&it), None);
    }
}
