//! Whether a session's branch or PR was handed on: the open item that owns its PR (pr_owner), the
//! gated board row its item was returned to with the PR (gated_row_owner), the item a PR's own
//! `Item:` lines name when the session only pushed to its branch (item_line_owner), the item the bucket
//! reads (handed_item), and a clean PR-less branch whose moved-on item already salvaged or landed
//! its work (handed_on: salvaged_here, superseded_here).

use super::bucket;
use super::fills::{board_feed, repo_prs};
use super::git;
use super::landing::{self, Ask, Keep};
use super::pass::Pass;
use crate::links_rules::joined;
use crate::queue::owners::Item;
use agent_core::forge::remote;
use fleet_base::ere::{digits, Ere};
use fleet_base::json::{self, Value};
use std::collections::BTreeSet;

/// `row:<id>` when board row `row` (project:id) is open, waits on a gate (`gated_re`,
/// planlinks::BOARD_GATED_RE) and names PR `n` of `repo` (owner/repo, lowercased) in its text or details, as
/// `<owner/repo>#<n>`, `<repo>#<n>` or its `.../<owner/repo>/pull/<n>` URL. A row gated
/// `pr/<owner>/<repo>/<n>` waits on that PR, so it owns nothing. agent-queue return --gate un-starts
/// the row behind its gate, and a row that names the PR owns it until a run of it lands the PR.
/// `item_prs` is the returned item's own `open_pr:`/`own_pr:` text (owned_prs): a return writes no PR into its row, so the
/// item that held the PR is the other place that says the row now owns it (ar-12719: ar-12351 returned behind
/// `pr/<base PR>` with #7806 open read keep).
/// Why: agent-20 handed unity-core#1271 back to row db-527 behind a gate and read keep (ar-8167).
pub fn gated_row_owner(
    cache: &str,
    gated_re: &str,
    row: &str,
    repo: &str,
    n: &str,
    item_prs: &str,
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
            && !tags
                .iter()
                .map(|t| tag(&t))
                .any(|t| t.to_lowercase() == own_gate)
    })?;
    let text = format!(
        "{}\n{}\n{item_prs}",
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

/// The first item PR `n` of `repo` (owner/repo, lowercased) names in its body's `Item:` lines (the
/// PR store's `items`) when none of them is `slug`, the session's moved-on item, nor any item of
/// queue `q` this session ran (`me`, `sid`: a follow-up or re-filed item it worked): the PR is that
/// item's, and the session only pushed to its branch. None for a PR naming no item, or one of
/// this session's, or one the store cannot answer for. The named item may be closed: the PR's
/// red and conflicts then surface on its author's session, never on a contributor's. Why: P290, P231 and four more parts pushed to
/// port/dispatch-switch, closed their items no-pr, and read STALLED on #7589's CI and conflicts,
/// which only its own item's session can act on (ar-12628).
fn item_line_owner(p: &Pass, q: &str, h: &Handed, repo: &str, slug: &str) -> Option<String> {
    if !digits(h.pr) || slug.is_empty() || slug == "-" {
        return None;
    }
    let rows = json::parse(&repo_prs(p, repo).ok()?)?;
    let pr = rows
        .items()
        .iter()
        .find(|r| r.at("number").text() == h.pr)?;
    let items = json::texts(pr.at("items"));
    let mine = |i: &String| {
        i == slug
            || json::stream(q).map_while(Result::ok).any(|(v, _)| {
                v.at("slug").as_str() == Some(i.as_str())
                    && Item::from_json(&v).of_session(h.me, h.sid)
            })
    };
    if items.iter().any(mine) {
        return None;
    }
    items.into_iter().next()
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

/// The PRs the item `slug` owned (`own_pr:` and `open_pr:` of its first record, space-joined; its `pr:` also lists
/// a base it only waited on, ar-10339), empty for no slug.
fn owned_prs(q: &str, slug: &str) -> String {
    if slug.is_empty() || slug == "-" {
        return String::new();
    }
    json::stream(q)
        .map_while(Result::ok)
        .map(|(v, _)| v)
        .find(|v| v.at("slug").as_str() == Some(slug))
        .map(|v| format!("{} {}", v.at("own_pr").text(), v.at("open_pr").text()))
        .unwrap_or_default()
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
        let paths = crate::checkout_work::ahead_paths(cwd, &base).join("\n");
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
/// moved and the item's own board row is gated and names the PR, or its item recorded it as own_pr (gated_row_owner, ar-8167, ar-12719).
/// `handed:<slug> pr <n>` when no item or row does, the relation is moved and the PR's `Item:`
/// lines name items, none of them this session's: the PR is the first named item's, and this
/// session only pushed to its branch (item_line_owner, ar-12628). Else the answer, so a moved one
/// keeps its relation wherever the PR is still this session's.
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
        let prs = owned_prs(q, own_of(h.answer));
        owner = pr_repo(h.clone, h.xr)
            .and_then(|repo| gated_row_owner(p.cache, p.gated_re, h.row, &repo, h.pr, &prs));
    }
    if owner.is_none() && open && h.rel == "moved" {
        owner = pr_repo(h.clone, h.xr).and_then(|repo| item_line_owner(p, q, h, &repo, own_slugs));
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
    use super::super::fills::tests::clone_of;
    use super::*;
    use agent_core::git_fixture::git;
    use fleet_base::test_util::Scratch;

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
        let own = |row| gated_row_owner(&c, RE, row, "o/r.x", "12", "");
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
        assert_eq!(gated_row_owner(&c, RE, "p:p-1", "o/r.x", "x", ""), None);
    }

    /// ar-12719: a return writes no PR into its row (ar-12351, #7806 behind `pr/<base PR>`), so the returned
    /// item's own `pr:` field names it.
    #[test]
    fn a_gated_row_owns_the_pr_its_returned_item_recorded_though_the_row_never_names_it() {
        let s = Scratch::new("handed-gated-item-pr");
        let c = board(
            &s,
            r#"{"project":"p","id":"p-1","state":"open","tags":["pr/O/R.x/7"],"text":"feat: stacked"},
               {"project":"p","id":"p-2","state":"open","tags":["pr/O/R.x/12"],"text":"feat: stacked"}"#,
        );
        let prs = "O/R.x#12 O/R.x#13";
        let own = |row, n, prs| gated_row_owner(&c, RE, row, "o/r.x", n, prs);
        assert_eq!(own("p:p-1", "12", prs).as_deref(), Some("row:p-1"));
        assert_eq!(own("p:p-1", "14", prs), None, "another PR");
        assert_eq!(own("p:p-1", "1", "O/R.x#12"), None, "a shorter number");
        assert_eq!(own("p:p-2", "12", prs), None, "gated on the PR itself");
    }

    /// ar-8167: a full name or a pull URL names the PR; a closed row owns nothing.
    #[test]
    fn an_open_pr_its_returned_items_gated_board_row_names_was_handed_back_to_that_row_done_naming_it_close_self_now(
    ) {
        let s = Scratch::new("handed-gated-returned");
        let row = |details: &str, tags: &str, state: &str| {
            board(
                &s,
                &format!(
                    r#"{{"project":"dodginballs","id":"db-527","state":"{state}","tags":{tags},"text":"feat(gameplay): dive","details":["{details}"]}},
                       {{"project":"dodginballs","id":"db-9","state":"open","tags":["after/x"],"text":"follow-up from o/c#9"}}"#
                ),
            )
        };
        let own = |c: &str| gated_row_owner(c, RE, "dodginballs:db-527", "o/c", "9", "");
        let c = row("land o/c#9", r#"["hold/gpu"]"#, "open");
        assert_eq!(own(&c).as_deref(), Some("row:db-527"));
        let c = row(
            "see https://github.com/O/C/pull/9",
            r#"["ask/abc"]"#,
            "open",
        );
        assert_eq!(own(&c).as_deref(), Some("row:db-527"));
        let c = row("land o/c#9", r#"["after/x"]"#, "done");
        assert_eq!(own(&c), None);
    }

    /// pr_owner over the `pr` field, with no own slugs.
    fn owner(q: &str, clone: &str, xr: &str, pr: &str, sid: &str, me: &str) -> Option<String> {
        let o = Owner {
            clone,
            xr,
            pr,
            fields: "pr",
            own: "-",
            sid,
            me,
        };
        pr_owner(q, &o)
    }

    /// ar-5184: an open item whose pr: lists <repo>#<pr>, the repo the clone's origin (any case) or a sibling repo's.
    #[test]
    fn an_open_pr_another_open_item_names_in_its_pr_is_handed_to_it_done_naming_the_item_close_self_now(
    ) {
        let s = Scratch::new("handed-pr-owner");
        let clone = origin_clone(&s);
        let q = r#"{"slug":"own","state":"done","pr":"o/c#9"}
{"slug":"bare","state":"queued","pr":"9"}
{"slug":"other","state":"queued","pr":"o/c#90 o/d#9"}
{"slug":"ucp-3413","state":"queued","pr":"o/x#1 O/C#9"}
{"slug":"sib","state":"running","pr":"o/s#9"}"#;
        assert_eq!(
            owner(q, &clone, "-", "9", "", "").as_deref(),
            Some("ucp-3413")
        );
        assert_eq!(owner(q, &clone, "o/s", "9", "", "").as_deref(), Some("sib"));
        // no open item names it: a done one, a bare number, another repo's or another number's
        let without: String = q
            .lines()
            .filter(|l| !l.contains("ucp-3413"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(owner(&without, &clone, "-", "9", "", ""), None);
        assert_eq!(owner(q, "-", "-", "9", "", ""), None);
        assert_eq!(owner(q, &clone, "-", "-", "", ""), None);
    }

    /// ar-5184, ar-5878: the session's own running or review item, and a worker's, own nothing here.
    #[test]
    fn an_open_pr_this_sessions_own_item_names_is_not_handed_unless_requeued() {
        let s = Scratch::new("handed-pr-owner-own");
        let clone = origin_clone(&s);
        // an item running or in review in this session is its own; a queued one that last ran here was
        // requeued and owns the PR, and a stateless row stops nothing
        let mine = r#"{"slug":"x"}
{"slug":"r1","state":"running","session":"lab:s1","pr":"o/c#9"}
{"slug":"r2","state":"review","sessions":"sid-1 sid-9","pr":"o/c#9"}
{"slug":"q1","state":"queued","session":"lab:s1","pr":"o/c#9"}"#;
        assert_eq!(
            owner(mine, &clone, "-", "9", "sid-9", "lab:s1").as_deref(),
            Some("q1")
        );
        let no_q1: String = mine
            .lines()
            .filter(|l| !l.contains("q1"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(owner(&no_q1, &clone, "-", "9", "sid-9", "lab:s1"), None);
        assert_eq!(
            owner(&no_q1, &clone, "-", "9", "sid-2", "lab:s2").as_deref(),
            Some("r1")
        );
        // a fleet worker's own item records its bare server:session; with its id it owns nothing here, without it it does (ar-5878)
        let wk =
            r#"{"slug":"w1","state":"running","session":"lab:s1","sessions":"sid-9","pr":"o/c#9"}"#;
        assert_eq!(
            owner(wk, &clone, "-", "9", "sid-9", "razer-laptop@lab:s1"),
            None
        );
        assert_eq!(
            owner(wk, &clone, "-", "9", "sid-2", "razer-laptop@lab:s1").as_deref(),
            Some("w1")
        );
    }

    // ar-10339: ar-10189 closed done stacked on ar-10188, which records #6205 as open_pr:.
    const MOVED: &str = "moved:ar-10189 moved on (done)";
    const STACKED: &str = r#"{"slug":"ar-10189","state":"done","session":"lab:s1","pr":"o/r#6210"}
{"slug":"ar-10188","state":"running","session":"lab:s2","open_pr":"o/r#6205"}"#;

    fn stacked<'a>(answer: &'a str, rel: &'a str) -> Handed<'a> {
        Handed {
            answer,
            rel,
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

    /// ar-12719: the returned item is done, so no open item owns #6205; its row, gated on the base PR, does.
    #[test]
    fn a_returned_items_gated_row_owns_the_pr_the_item_recorded_end_to_end() {
        let s = Scratch::new("handed-returned-row");
        let cache = board(
            &s,
            r#"{"project":"p","id":"p-1","state":"open","tags":["pr/o/r/6000"],"text":"feat: stacked"}"#,
        );
        let q = r#"{"slug":"ar-1","state":"done","session":"lab:s1","own_pr":"o/r#6205"}"#;
        let p = super::super::fills::tests::pass(&cache, "");
        let h = Handed {
            row: "p:p-1",
            ..stacked("moved:ar-1 moved on (done)", "moved")
        };
        assert_eq!(handed_item(&p, q, &h), "handed:row:p-1 pr 6205");
        let other = Handed { pr: "6206", ..h };
        assert_eq!(handed_item(&p, q, &other), "moved:ar-1 moved on (done)");
    }

    fn handed_of(q: &str, answer: &str, rel: &str) -> String {
        let s = Scratch::new("handed-stacked");
        let cache = s.0.to_string_lossy().into_owned();
        let p = super::super::fills::tests::pass(&cache, "");
        handed_item(&p, q, &stacked(answer, rel))
    }

    #[test]
    fn a_stacked_items_base_pr_is_the_base_items_not_its_own_unlanded_work() {
        let want = "handed:ar-10188 pr 6205";
        assert_eq!(handed_of(STACKED, MOVED, "moved"), want);
        assert_eq!(handed_of(STACKED, MOVED, "-"), want, "no item joined");
        let o = Owner {
            clone: "-",
            xr: "o/r",
            pr: "6205",
            fields: landing::PR_FIELDS,
            own: "-",
            sid: "sid-1",
            me: "lab:s1",
        };
        assert_eq!(pr_owner(STACKED, &o).as_deref(), Some("ar-10188"));
    }

    // ar-12628: P239a pushed to the shared port/dispatch-switch and closed ar-10849 no-pr; the draft
    // #7589 is ar-12240's by its Item: lines, and its CI and conflicts read STALLED here.
    #[test]
    fn a_contributor_to_another_items_pr_is_handed_off_not_stalled() {
        use super::super::bucket::session_bucket;
        use super::super::bucket::tests::{f, rule};
        let s = Scratch::new("handed-item-lines");
        let ss = super::super::fills::tests::sync(
            &s.0,
            r#"echo '[{"number":7589,"state":"OPEN","items":["ar-12240","ar-12333"]},{"number":7600,"state":"OPEN","items":[]}]'"#,
        );
        let cache = s.0.to_string_lossy().into_owned();
        let p = super::super::fills::tests::pass(&cache, &ss);
        let q = r#"{"slug":"ar-10849","state":"done","session":"lab:s1"}
{"slug":"ar-12240","state":"done","session":"lab:s2"}"#;
        let of = |answer: &'static str, rel: &'static str, pr: &'static str| {
            let h = Handed {
                pr,
                ..stacked(answer, rel)
            };
            handed_item(&p, q, &h)
        };
        let moved = "moved:ar-10849 moved on (done)";
        let got = of(moved, "moved", "7589");
        assert_eq!(got, "handed:ar-12240 pr 7589");
        let row = |item: &str| {
            let facts = f("idle 0 0 0 30 1 0 0 7589 OPEN PASS 1 - - - yes");
            session_bucket(&facts.with(20, item), &rule())
        };
        assert!(
            row(&got).starts_with("DONE PR #7589 handed to item ar-12240"),
            "{}",
            row(&got)
        );
        assert!(
            row(moved).starts_with("STALLED"),
            "negative control: {}",
            row(moved)
        );
        // the author's item is named, so the PR stays its own
        let author = "moved:ar-12240 moved on (done)";
        assert_eq!(of(author, "moved", "7589"), author);
        // a PR naming another item this session ran (a re-filed follow-up) stays its own
        let refiled = format!(
            "{q}\n{}",
            r#"{"slug":"ar-12333","state":"done","session":"lab:s1"}"#
        );
        let h = Handed {
            pr: "7589",
            ..stacked(moved, "moved")
        };
        assert_eq!(handed_item(&p, &refiled, &h), moved);
        // a PR naming no item, or a session whose item still runs here, keeps the PR
        assert_eq!(of(moved, "moved", "7600"), moved);
        assert_eq!(of("own:ar-12609", "own", "7589"), "own:ar-12609");
    }

    #[test]
    fn a_base_that_lists_no_open_pr_hands_nothing_on() {
        let own_only = STACKED.lines().next().unwrap();
        assert_eq!(handed_of(own_only, MOVED, "moved"), MOVED);
        let done = STACKED.replace("running", "done");
        assert_eq!(handed_of(&done, MOVED, "moved"), MOVED, "a done base");
    }

    #[test]
    fn open_pr_owns_nothing_with_own_nor_for_the_sessions_own_item() {
        assert_eq!(
            handed_of(STACKED, "own:ar-10188", "own"),
            "own:ar-10188",
            "with own, only a land step owns"
        );
        let mine = r#"{"slug":"x","state":"running","session":"lab:s1","open_pr":"o/r#6205"}"#;
        assert_eq!(handed_of(mine, MOVED, "moved"), MOVED);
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

    #[test]
    fn a_branch_whose_paths_a_later_merge_changed_is_superseded() {
        let s = Scratch::new("handed-superseded");
        let d = s.0.to_string_lossy().into_owned();
        git(&s.0, &["init", "-q"]);
        std::fs::write(s.0.join("a"), "1").unwrap();
        git(&s.0, &["add", "a"]);
        git(&s.0, &["commit", "-qm", "one"]);
        std::fs::write(s.0.join("a"), "2").unwrap();
        git(&s.0, &["commit", "-qam", "two"]);
        let sha = git(&s.0, &["rev-parse", "HEAD"]);
        let at: i64 = git(&s.0, &["log", "-1", "--format=%ct"]).parse().unwrap();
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
        assert!(!superseded_here(&q, "x", &d, "", &now), "no ahead path");
        assert!(!superseded_here(&q, "x", "-", "a", &now), "no checkout");
        assert!(!superseded_here(&q, "x", &d, "a", ""), "no head time");
        let failed = q.replace(r#""outcome":"landed""#, r#""outcome":"failed""#);
        assert!(
            !superseded_here(&failed, "x", &d, "a", &now),
            "a failed item"
        );
        let unmerged = r#"{"slug":"x","outcome":"landed"}"#;
        assert!(
            !superseded_here(unmerged, "x", &d, "a", &now),
            "no merge recorded"
        );
        let gone = r#"{"slug":"x","outcome":"landed","merged":"0123456789abcdef0123456789abcdef01234567"}"#;
        assert!(
            !superseded_here(gone, "x", &d, "a", &now),
            "a merge this clone lacks"
        );
        let salv = format!(r#"{{"slug":"x","salvage":"b@{sha}"}}"#);
        assert!(salvaged_here(&salv, "x", &d));
        assert!(!salvaged_here(&salv, "y", &d));
    }

    /// A clone at `dir/c` whose origin is O/c, the repo every PR below is of.
    fn origin_clone(s: &Scratch) -> String {
        clone_of(&s.0, "c", "git@github.com:O/c.git")
    }

    /// handed_item's words for open PR o/c#9 of `clone`, clean and in the PR, run by sid-9 on lab:s1.
    fn open9<'a>(clone: &'a str, answer: &'a str, rel: &'a str) -> Handed<'a> {
        Handed {
            answer,
            rel,
            state: "OPEN",
            clone,
            xr: "-",
            pr: "9",
            dirty: "0",
            in_pr: "1",
            job: "-",
            sid: "sid-9",
            me: "lab:s1",
            row: "-",
        }
    }

    const REGATE: &str = r#"{"slug":"own","state":"done","pr":"o/c#9"}
{"slug":"bare","state":"queued","pr":"9"}
{"slug":"other","state":"queued","pr":"o/c#90 o/d#9"}
{"slug":"ucp-3413","state":"queued","pr":"o/x#1 O/C#9"}
{"slug":"sib","state":"running","pr":"o/s#9"}"#;

    // ar-5184: agent-60 handed red #3320 to the re-gate item ucp-3413 and read STALLED CI red.
    #[test]
    fn an_open_pr_another_open_items_pr_names_is_handed_to_it_when_nothing_here_is_outside_it() {
        let s = Scratch::new("handed-regate");
        let (cache, c) = (s.0.to_string_lossy().into_owned(), origin_clone(&s));
        let p = super::super::fills::tests::pass(&cache, "");
        let m = "moved:a moved on (queued)";
        let want = "handed:ucp-3413 pr 9";
        let of = |h: &Handed| handed_item(&p, REGATE, h);
        assert_eq!(of(&open9(&c, "-", "-")), want);
        assert_eq!(of(&open9(&c, m, "moved")), want);
        let dirty = Handed {
            dirty: "2",
            ..open9(&c, m, "moved")
        };
        assert_eq!(of(&dirty), m, "dirt outside the PR");
        let past = Handed {
            in_pr: "0",
            ..open9(&c, m, "moved")
        };
        assert_eq!(of(&past), m, "HEAD past the PR");
        let gate = Handed {
            job: "gate",
            ..open9(&c, m, "moved")
        };
        assert_eq!(of(&gate), m, "a live gate");
        assert_eq!(of(&open9(&c, "own:a", "own")), "own:a", "a pr: owner alone");
        assert_eq!(of(&open9(&c, "review:a pr 9", "review")), "review:a pr 9");
        let merged = Handed {
            state: "MERGED",
            ..open9(&c, "-", "-")
        };
        assert_eq!(of(&merged), "-");
    }

    /// Item a running here on PR o/c#9 and its land step land-a in state `st`, titled `t`.
    fn step(t: &str, st: &str) -> String {
        format!(
            r#"{{"slug":"a","state":"running","session":"lab:s1","sessions":"sid-9","pr":"o/c#9"}}
{{"slug":"land-a","state":"{st}","after":"hc-2047","from":"item:a","title":"{t}"}}"#
        )
    }

    // ar-9523: agent-33 filed a land step for #5733 behind hold:forgejo, named only in its title,
    // and sat keep "land it" with ar-9360 running here.
    #[test]
    fn an_open_pr_its_items_queued_land_step_names_is_handed_to_that_step() {
        let s = Scratch::new("handed-land-step");
        let (cache, c) = (s.0.to_string_lossy().into_owned(), origin_clone(&s));
        let p = super::super::fills::tests::pass(&cache, "");
        let want = "handed:land-a pr 9";
        let own = |q: &str, h: Handed| handed_item(&p, q, &Handed { job: "none", ..h });
        let q = step("land O/C#9 (a) once the forge answers", "queued");
        assert_eq!(own(&q, open9(&c, "own:a", "own")), want);
        assert_eq!(own(&q, open9(&c, "-", "-")), want);
        let url = step("Land: https://github.com/O/C/pull/9", "queued");
        assert_eq!(own(&url, open9(&c, "own:a", "own")), want);
        // agent-queue add "<task>" stores no title: the first task line is the headline
        let task = r#"{"slug":"land-a","state":"queued","task":"\nland o/c#9 (a) once the forge answers\nmore"}"#;
        assert_eq!(own(task, open9(&c, "own:a", "own")), want);
        for t in [
            "land o/c#90 once the forge answers",
            "land #9 once the forge answers",
            "landing o/c#9",
            "fix o/c#9",
        ] {
            let q = step(t, "queued");
            assert_eq!(own(&q, open9(&c, "own:a", "own")), "own:a", "{t}");
        }
        let done = step("land o/c#9", "done");
        assert_eq!(
            own(&done, open9(&c, "own:a", "own")),
            "own:a",
            "a done step"
        );
        let dirty = Handed {
            dirty: "2",
            ..open9(&c, "own:a", "own")
        };
        assert_eq!(own(&q, dirty), "own:a");
        let past = Handed {
            in_pr: "0",
            ..open9(&c, "own:a", "own")
        };
        assert_eq!(own(&q, past), "own:a");
        let gate = Handed {
            job: "gate",
            ..open9(&c, "own:a", "own")
        };
        assert_eq!(handed_item(&p, &q, &gate), "own:a", "a live gate");
        let pr_only = r#"{"slug":"ucp-3413","state":"queued","pr":"o/c#9"}"#;
        assert_eq!(
            own(pr_only, open9(&c, "own:a", "own")),
            "own:a",
            "with own, a pr: owner alone"
        );
        // the lander's own step, requeued while its session holds it: the session is landing it
        assert_eq!(own(&q, open9(&c, "own:land-a", "own")), "own:land-a");
        assert_eq!(own(&q, open9(&c, "own:b,land-a", "own")), "own:b,land-a");
    }

    // ar-8167: agent-20 handed unity-core#1271 back to row db-527 behind at/2026-12-04/0600 and
    // read keep forever.
    #[test]
    fn an_open_pr_its_moved_items_gated_row_names_is_handed_back_to_that_row() {
        let s = Scratch::new("handed-row");
        let c = origin_clone(&s);
        let row = |t: &str, tags: &str| {
            board(
                &s,
                &format!(
                    r#"{{"project":"dodginballs","id":"db-527","state":"open","tags":{tags},"text":"feat(gameplay): dive","details":["{t}"]}},
                       {{"project":"dodginballs","id":"db-9","state":"open","tags":["after/x"],"text":"follow-up from o/c#9"}}"#
                ),
            )
        };
        let q = r#"{"slug":"db-527","state":"done","from":"board:dodginballs:db-527"}"#;
        let m = "moved:db-527 moved on (cancelled)";
        let db527 = Handed {
            row: "dodginballs:db-527",
            ..open9(&c, m, "moved")
        };
        let of = |cache: &str, q: &str, h: &Handed| {
            let mut p = super::super::fills::tests::pass(cache, "");
            p.gated_re = RE;
            handed_item(&p, q, h)
        };
        let cache = row(
            "land the branch and C#9 once the gate clears",
            r#"["at/2026-12-04/0600"]"#,
        );
        assert_eq!(of(&cache, q, &db527), "handed:row:db-527 pr 9");
        let item = r#"{"slug":"ucp-3413","state":"queued","pr":"o/c#9"}"#;
        assert_eq!(
            of(&cache, item, &db527),
            "handed:ucp-3413 pr 9",
            "an open item outranks the row"
        );
        let other = Handed {
            row: "dodginballs:db-9",
            ..open9(&c, "-", "-")
        };
        assert_eq!(of(&cache, q, &other), "-", "no item, so no hand-back");
        assert_eq!(
            of(&cache, q, &open9(&c, m, "moved")),
            m,
            "an item with no row"
        );
        for (t, tags) in [
            ("land o/c#9", r#"["size/s"]"#),
            ("land o/c#9 #pr/o/c/9", r#"["pr/o/c/9"]"#),
            ("land other/c#9, c-d#9 and c#90", r#"["after/x"]"#),
        ] {
            let cache = row(t, tags);
            assert_eq!(of(&cache, q, &db527), m, "{t} {tags}");
        }
        let cache = row("land o/c#9", r#"["after/x"]"#);
        let dirty = Handed {
            dirty: "2",
            ..db527
        };
        assert_eq!(of(&cache, q, &dirty), m, "work outside the PR");
    }

    /// A row with no moved-on item has nothing to compare the PR's items with, so no item owns its PR.
    #[test]
    fn a_pr_names_another_items_work_only_to_a_row_whose_own_item_is_known() {
        let s = Scratch::new("handed-item-lines-slug");
        let ss = super::super::fills::tests::sync(
            &s.0,
            r#"echo '[{"number":7589,"state":"OPEN","items":["ar-12240"]}]'"#,
        );
        let cache = s.0.to_string_lossy().into_owned();
        let p = super::super::fills::tests::pass(&cache, &ss);
        let h = Handed {
            pr: "7589",
            ..stacked("-", "-")
        };
        let owner = |slug: &str| item_line_owner(&p, "", &h, "o/r", slug);
        assert_eq!(owner("ar-10849").as_deref(), Some("ar-12240"));
        assert_eq!(owner("ar-12240"), None, "its own item");
        assert_eq!(owner(""), None);
        assert_eq!(owner("-"), None);
    }
}
