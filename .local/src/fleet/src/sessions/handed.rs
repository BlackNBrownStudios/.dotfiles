//! Whether a session's branch or PR was handed on: the open item that owns its PR (pr_owner), the
//! gated board row its item was returned to with the PR (gated_row_owner), the item the bucket
//! reads (handed_item), and a clean PR-less branch whose moved-on item already salvaged or landed
//! its work (handed_on: salvaged_here, superseded_here).

use super::bucket;
use super::fills::board_feed;
use super::git;
use super::landing::{self, Ask, Keep};
use super::pass::Pass;
use crate::ere::{digits, Ere};
use crate::json::{self, Value};
use agent_core::forge::remote;
use std::collections::BTreeSet;
use std::process::{Command, Stdio};

/// A row field as jq's `. // ""` reads it, joined by `sep` when it is an array.
pub(super) fn joined(v: &Value, sep: &str) -> String {
    match v {
        Value::Arr(a) => a.iter().map(Value::text).collect::<Vec<_>>().join(sep),
        v if v.truthy() => v.text(),
        _ => String::new(),
    }
}

/// `row:<id>` when board row `row` (project:id) is open, waits on a gate (`gated_re`, plan-phases.sh
/// BOARD_GATED_RE) and names PR `n` of `repo` (owner/repo, lowercased) in its text or details, as
/// `<owner/repo>#<n>`, `<repo>#<n>` or its `.../<owner/repo>/pull/<n>` URL. A row gated
/// `pr/<owner>/<repo>/<n>` waits on that PR, so it owns nothing. agent-queue return --gate un-starts
/// the row behind its gate, and a row that names the PR owns it until a run of it lands the PR.
/// Why: agent-20 handed unity-core#1271 back to row db-527 behind a gate and read keep (ar-8167).
pub fn gated_row_owner(
    cache: &str,
    gated_re: &str,
    row: &str,
    repo: &str,
    n: &str,
) -> Option<String> {
    let (project, id) = row.split_once(':')?;
    if !repo.contains('/') || !digits(n) {
        return None;
    }
    let board = json::parse(&board_feed(cache))?;
    let e = repo.replace('.', "\\.");
    let b = e.split_once('/').map_or(e.as_str(), |(_, r)| r);
    let names = Ere::new(&format!(
        "(^|[^a-z0-9_./-])({e}|{b})#{n}([^0-9]|$)|/{e}/pulls?/{n}([^0-9]|$)"
    ));
    let gated = Ere::new(gated_re);
    let own_gate = format!("pr/{repo}/{n}");
    let r = board.at("rows").items().iter().find(|r| {
        let tags = r.at("tags").items();
        let tag = |t: &&Value| t.as_str().map(str::to_string).unwrap_or_default();
        r.at("project").as_str() == Some(project)
            && r.at("id").as_str() == Some(id)
            && r.at("state").as_str() == Some("open")
            && tags.iter().map(|t| tag(&t)).any(|t| gated.is_match(&t))
            && !tags.iter().map(|t| tag(&t)).any(|t| t == own_gate)
    })?;
    let text = format!(
        "{}\n{}",
        joined(r.at("text"), "\n"),
        joined(r.at("details"), "\n")
    );
    names
        .is_match(&text.to_lowercase())
        .then(|| format!("row:{id}"))
}

/// The PR's owner/repo, lowercased: the sibling repo `xr` of a PR sibling_pr found, else `clone`'s
/// origin; None with neither.
pub fn pr_repo(clone: &str, xr: &str) -> Option<String> {
    let r = if xr.is_empty() || xr == "-" {
        if clone.is_empty() || clone == "-" {
            return None;
        }
        git::origin_repo(clone)
    } else {
        xr.to_string()
    };
    (!r.is_empty()).then(|| r.to_lowercase())
}

/// An owner ask: PR `pr` (digits) of `clone`'s or `xr`'s repo, the item fields that list it, the
/// session's own item slugs, its session id and `<server>:<tmux session>`.
pub struct Owner<'a> {
    pub clone: &'a str,
    pub xr: &'a str,
    pub pr: &'a str,
    pub fields: &'a str,
    pub own: &'a str,
    pub sid: &'a str,
    pub me: &'a str,
}

/// The slug of the first open item whose `fields` list the PR or that is a land step of it
/// (landing.rs open_pr_owner), else None. A bare number names no repo and so no PR here.
pub fn pr_owner(q: &str, o: &Owner) -> Option<String> {
    if !digits(o.pr) {
        return None;
    }
    let pr = format!("{}#{}", pr_repo(o.clone, o.xr)?, o.pr);
    let ask = Ask {
        pr: &pr,
        keep: Keep::Live,
        fields: o.fields,
        own: o.own,
        sid: o.sid,
        me: o.me,
    };
    landing::open_pr_owner(q, &ask)
}

/// The first queue item with this slug that has `key`, as text.
fn first_of(q: &str, slug: &str, also: impl Fn(&Value) -> bool, key: &str) -> Option<String> {
    json::stream(q)
        .map_while(Result::ok)
        .map(|(v, _)| v)
        .find(|v| v.at("slug").as_str() == Some(slug) && also(v) && v.at(key).truthy())
        .map(|v| v.at(key).text())
        .filter(|s| !s.is_empty())
}

/// The item that moved on from this session carries `dir`'s HEAD in its `salvage:`
/// (`<branch>@<sha>`): that sha, or one built on it by a later run's handoff. agent-queue handoff
/// writes it only once that head is on origin, so the branch is not this session's to land
/// (ar-2777). A sha this clone lacks holds nothing.
pub fn salvaged_here(q: &str, slug: &str, dir: &str) -> bool {
    let Some(sv) = first_of(q, slug, |_| true, "salvage") else {
        return false;
    };
    let sha = sv.rsplit_once('@').map_or(sv.as_str(), |(_, s)| s);
    git::git_ok(dir, &["merge-base", "--is-ancestor", "HEAD", sha])
}

/// The item that moved on from this session landed (outcome landed) with merged commits, every
/// path this branch holds ahead of the base (`paths`, one a line) is one those commits changed,
/// and HEAD's committer time `head_at` is no newer than the newest of them: the commits here were a
/// draft the landing came after. An edit after the merge, a merged commit `dir` lacks, or a path no
/// merge changed holds the branch. Each merge counts by its first-parent diff, so a rebase-merged
/// PR shows only its last commit's files: that fails closed (ar-5157).
pub fn superseded_here(q: &str, slug: &str, dir: &str, paths: &str, head_at: &str) -> bool {
    if paths.is_empty() || dir == "-" || !digits(head_at) {
        return false;
    }
    let landed = |v: &Value| v.at("outcome").as_str() == Some("landed");
    let Some(merged) = first_of(q, slug, landed, "merged") else {
        return false;
    };
    let mut newest = 0;
    let mut changed = BTreeSet::new();
    for c in merged.split_whitespace() {
        let at = remote::git(
            dir,
            &["log", "-1", "--format=%ct", &format!("{c}^{{commit}}")],
        );
        let Some(at) = at.and_then(|t| t.trim().parse::<i64>().ok()) else {
            return false;
        };
        newest = newest.max(at);
        let diff = remote::git(dir, &["diff", "--name-only", &format!("{c}^1"), c]);
        changed.extend(diff.unwrap_or_default().lines().map(str::to_string));
    }
    head_at.parse::<i64>().is_ok_and(|h| h <= newest)
        && paths
            .lines()
            .filter(|l| !l.is_empty())
            .all(|l| changed.contains(l))
}

/// fleet-worker-panel.sh's `ahead_paths <dir> <base>`: the files `dir`'s branch holds ahead of the
/// base. A bridge until that lib is ported: one home for the rule the panel and the row share.
fn ahead_paths(lib: &str, dir: &str, base: &str) -> String {
    crate::output(
        Command::new("bash")
            .args([
                "-c",
                r#". "$1" && ahead_paths "$2" "$3""#,
                "_",
                lib,
                dir,
                base,
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    .unwrap_or_default()
}

/// A clean, PR-less branch whose item moved on holds nothing to land: on this machine (`host` -)
/// its HEAD is the item's salvage, or here or on a worker it only drafts what the item's merged
/// commits landed (a worker's row carries `.git.ahead_paths` and `.git.head_at`, read against this
/// machine's clone `gd` of its repo).
pub fn handed_on(p: &Pass, q: &str, w: [&str; 5]) -> bool {
    let [host, slug, cwd, gd, row] = w;
    if host == "-" {
        if salvaged_here(q, slug, cwd) {
            return true;
        }
        let base = git::default_base(cwd, &p.base());
        let paths = ahead_paths(p.panel_lib, cwd, &base);
        let head_at = remote::git(cwd, &["log", "-1", "--format=%ct", "HEAD"]).unwrap_or_default();
        return superseded_here(q, slug, cwd, &paths, head_at.trim());
    }
    if gd == "-" {
        return false;
    }
    git::fetch_once(gd, p.cache);
    let row = json::parse(row).unwrap_or(Value::Null);
    let g = row.at("git");
    let paths: Vec<String> = g
        .at("ahead_paths")
        .items()
        .iter()
        .map(Value::text)
        .collect();
    let head_at = g.at("head_at");
    let head_at = if head_at.truthy() {
        head_at.text()
    } else {
        String::new()
    };
    superseded_here(q, slug, gd, &paths.join("\n"), &head_at)
}

/// handed_item's words: item_of's answer, its relation, the PR state, the clone, the sibling repo,
/// the PR, dirty, in_pr, job, session id, `<server>:<tmux session>` and the item's board row.
pub struct Handed<'a> {
    pub answer: &'a str,
    pub rel: &'a str,
    pub state: &'a str,
    pub clone: &'a str,
    pub xr: &'a str,
    pub pr: &'a str,
    pub dirty: &'a str,
    pub in_pr: &'a str,
    pub job: &'a str,
    pub sid: &'a str,
    pub me: &'a str,
    pub row: &'a str,
}

/// The own slugs of an `own:` answer (its text after the first `:`, to the first
/// space), `-` for none: an empty list would read a slugless item as the session's own.
fn own_of(answer: &str) -> &str {
    let rest = answer.split_once(':').map_or(answer, |(_, r)| r);
    match rest.split(' ').next() {
        Some(s) if !s.is_empty() => s,
        _ => "-",
    }
}

/// The item the bucket reads: `handed:<slug> pr <n>` when the PR is open, pr_owner names an open
/// item that owns it, and handed_off passes on it. With the relation - or moved, an item whose
/// `pr:` or `open_pr:` lists it (a re-gate item, ar-5184; a stacked item's base, ar-10339) or a land
/// step of it; with own, a land step
/// only (the follow-up the session filed to land its PR behind a blocker, ar-9523), and the
/// session's own items never own it. `handed:row:<id> pr <n>` when no item does, the relation is
/// moved and the item's own board row is gated and names the PR (gated_row_owner, ar-8167). Else
/// the answer, so a moved one keeps its relation wherever the PR is still this session's.
pub fn handed_item(p: &Pass, q: &str, h: &Handed) -> String {
    let open = h.state == "OPEN";
    let own_slugs = own_of(h.answer);
    let ask = |fields, own| Owner {
        clone: h.clone,
        xr: h.xr,
        pr: h.pr,
        fields,
        own,
        sid: h.sid,
        me: h.me,
    };
    let mut owner = match (open, h.rel) {
        (true, "-" | "moved") => pr_owner(q, &ask(landing::PR_FIELDS, "-")),
        (true, "own") => pr_owner(q, &ask("", own_slugs)),
        _ => None,
    };
    if owner.is_none() && open && h.rel == "moved" && !h.row.is_empty() && h.row != "-" {
        owner = pr_repo(h.clone, h.xr)
            .and_then(|repo| gated_row_owner(p.cache, p.gated_re, h.row, &repo, h.pr));
    }
    match owner {
        Some(o) => {
            let item = format!("handed:{o} pr {}", h.pr);
            if bucket::handed_off(&item, h.pr, h.dirty, h.in_pr, h.job) {
                item
            } else {
                h.answer.to_string()
            }
        }
        None => h.answer.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Scratch;

    fn board(s: &Scratch, rows: &str) -> String {
        std::fs::write(s.0.join("board.json"), format!(r#"{{"rows":[{rows}]}}"#)).unwrap();
        s.0.to_string_lossy().into_owned()
    }

    const RE: &str = "^(after|at|ask|pr|hold|rbw|nightly|outbox)/";

    #[test]
    fn a_gated_row_that_names_the_pr_owns_it() {
        let s = Scratch::new("handed-gated");
        let c = board(
            &s,
            r#"{"project":"p","id":"p-1","state":"open","tags":["at/2026-12-04/0600"],"text":"land O/R.x#12 then","details":["see https://github.com/o/r.x/pull/12"]},
               {"project":"p","id":"p-2","state":"open","tags":["at/x"],"text":"r.x#12"},
               {"project":"p","id":"p-3","state":"open","tags":["pr/o/r.x/12"],"text":"o/r.x#12"},
               {"project":"p","id":"p-4","state":"open","tags":[],"text":"o/r.x#12"},
               {"project":"p","id":"p-5","state":"open","tags":["at/x"],"text":"o/rax#12 o/r.x#123"}"#,
        );
        let own = |row| gated_row_owner(&c, RE, row, "o/r.x", "12");
        assert_eq!(own("p:p-1").as_deref(), Some("row:p-1"));
        assert_eq!(
            own("p:p-2").as_deref(),
            Some("row:p-2"),
            "the bare repo name"
        );
        assert_eq!(own("p:p-3"), None, "a row gated on the PR waits on it");
        assert_eq!(own("p:p-4"), None, "an ungated row");
        assert_eq!(
            own("p:p-5"),
            None,
            "a dot is a dot, a longer number is another PR"
        );
        assert_eq!(gated_row_owner(&c, RE, "p:p-1", "o/r.x", "x"), None);
    }

    #[test]
    fn a_stacked_items_base_pr_is_the_base_items_not_its_own_unlanded_work() {
        // ar-10339: ar-10189 closed done stacked on ar-10188, which records #6205 as open_pr:.
        let s = Scratch::new("handed-stacked");
        let cache = s.0.to_string_lossy().into_owned();
        let p = super::super::fills::tests::pass(&cache, "");
        let moved = "moved:ar-10189 moved on (done)";
        fn h(answer: &str) -> Handed<'_> {
            Handed {
                answer,
                rel: "moved",
                state: "OPEN",
                clone: "-",
                xr: "o/r",
                pr: "6205",
                dirty: "0",
                in_pr: "1",
                job: "-",
                sid: "sid-1",
                me: "lab:s1",
                row: "-",
            }
        }
        let q = r#"{"slug":"ar-10189","state":"done","session":"lab:s1","pr":"o/r#6210"}
{"slug":"ar-10188","state":"running","session":"lab:s2","open_pr":"o/r#6205"}"#;
        assert_eq!(
            pr_owner(
                q,
                &Owner {
                    clone: "-",
                    xr: "o/r",
                    pr: "6205",
                    fields: landing::PR_FIELDS,
                    own: "-",
                    sid: "sid-1",
                    me: "lab:s1"
                }
            )
            .as_deref(),
            Some("ar-10188")
        );
        assert_eq!(
            handed_item(&p, q, &h(moved)),
            "handed:ar-10188 pr 6205",
            "the base item owns its open PR"
        );
        let none = r#"{"slug":"ar-10189","state":"done","session":"lab:s1","pr":"o/r#6210"}"#;
        assert_eq!(
            handed_item(&p, none, &h(moved)),
            moved,
            "no owner, no handoff"
        );
        let mut dash = h(moved);
        dash.rel = "-";
        assert_eq!(
            handed_item(&p, q, &dash),
            "handed:ar-10188 pr 6205",
            "no item joined: the same read"
        );
        let mut own = h("own:ar-10188");
        own.rel = "own";
        assert_eq!(
            handed_item(&p, q, &own),
            "own:ar-10188",
            "with own, open_pr: owns nothing"
        );
        let mine = r#"{"slug":"x","state":"running","session":"lab:s1","open_pr":"o/r#6205"}"#;
        assert_eq!(
            handed_item(&p, mine, &h(moved)),
            moved,
            "the session's own running item is not another's"
        );
        let landed = q.replace("running", "done");
        assert_eq!(
            handed_item(&p, &landed, &h(moved)),
            moved,
            "a base item that is done owns nothing"
        );
    }

    #[test]
    fn an_answer_with_no_own_slugs_names_none() {
        assert_eq!(own_of("own:a,b moved on"), "a,b");
        assert_eq!(own_of("own:land-a"), "land-a");
        assert_eq!(own_of("own:"), "-");
        assert_eq!(own_of("own: x"), "-");
    }

    #[test]
    fn pr_repo_takes_the_sibling_then_the_clone() {
        assert_eq!(pr_repo("-", "O/R").as_deref(), Some("o/r"));
        assert_eq!(pr_repo("-", "-"), None);
        assert_eq!(pr_repo("", ""), None);
    }

    fn git(dir: &std::path::Path, args: &[&str]) -> String {
        remote::git(&dir.to_string_lossy(), args).unwrap_or_default()
    }

    #[test]
    fn a_branch_whose_paths_a_later_merge_changed_is_superseded() {
        let s = Scratch::new("handed-superseded");
        let d = s.0.to_string_lossy().into_owned();
        let env = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ];
        git(&s.0, &["init", "-q"]);
        std::fs::write(s.0.join("a"), "1").unwrap();
        git(&s.0, &["add", "a"]);
        git(&s.0, &[&env[..], &["commit", "-qm", "one"]].concat());
        std::fs::write(s.0.join("a"), "2").unwrap();
        git(&s.0, &[&env[..], &["commit", "-qam", "two"]].concat());
        let sha = git(&s.0, &["rev-parse", "HEAD"]).trim().to_string();
        let at: i64 = git(&s.0, &["log", "-1", "--format=%ct"])
            .trim()
            .parse()
            .unwrap();
        let q = format!(r#"{{"slug":"x","outcome":"landed","merged":"{sha}"}}"#);
        let (now, later) = (at.to_string(), (at + 1).to_string());
        assert!(superseded_here(&q, "x", &d, "a", &now));
        assert!(
            !superseded_here(&q, "x", &d, "a", &later),
            "an edit after the merge"
        );
        assert!(
            !superseded_here(&q, "x", &d, "a\nb", &now),
            "a path no merge changed"
        );
        assert!(!superseded_here(&q, "y", &d, "a", &now));
        let gone = r#"{"slug":"x","outcome":"landed","merged":"0123456789abcdef0123456789abcdef01234567"}"#;
        assert!(
            !superseded_here(gone, "x", &d, "a", &now),
            "a merge this clone lacks"
        );
        let salv = format!(r#"{{"slug":"x","salvage":"b@{sha}"}}"#);
        assert!(salvaged_here(&salv, "x", &d));
        assert!(!salvaged_here(&salv, "y", &d));
    }
}
