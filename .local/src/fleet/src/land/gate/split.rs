//! An item split over several PRs. settle_prior sees only the PRs an item records, and a full landing closes the item,
//! which frees every item held after: it. So before it, an open PR in any repo of this PR's owner whose body names the
//! item (its first "Item:" line, as own_item reads it) refuses the landing as a recorded one does: the item is split, so
//! this PR lands --partial and that one closes it. A PR that is merged already cannot be held back, so the gate hands its
//! siblings back and the run records it as that partial landing (`order.rs` split_gate). Why: ar-2653 closed on public #2278 while private #949, naming it, was open and
//! unrecorded, freeing an after: hold early (2026-11-17, ar-2665). The search (open_prs) reads GitHub's index (a PR opened
//! under a minute ago may not be in it yet; on a spent GraphQL budget the gh wrapper waits for its reset, ar-6683) and
//! lists the owner's open Forgejo PRs, which GitHub cannot see. Then the PRs the item's plan names with no "Item:" line,
//! then the pair repo's pushed branches (`pair`).

use std::path::Path;

use super::ctx::{opt, text, Ctx};
use super::{die, hold, pair, Gate};
use crate::land::open_prs::{self, Live};
use fleet_base::json::Value;

// gate: al-split-gate
/// The open PRs naming the item that a landing of an already MERGED PR leaves to land; for an unmerged one they refuse it.
pub fn gate(c: &Ctx, merged: bool) -> Gate<Vec<String>> {
    if c.partial || c.nwo().is_none() {
        return Ok(Vec::new());
    }
    let item = &c.item;
    let hits = naming(c, None).or_else(|e| {
        hold::pair_held(c, &format!("the search for open PRs naming {item}"), &e)?;
        // gate: al-split-gate
        die(search_failed(item, &e))
    })?;
    let open = others(c, &hits);
    if merged && !open.is_empty() {
        return Ok(open);
    }
    // gate: al-split-gate
    stop(c, &open, &format!("names {item}"))?;
    plan_prs(c, &hits)?;
    pair::gate(c)?;
    Ok(Vec::new())
}

/// Why a full landing stops when the search for open PRs naming ITEM failed with E: nothing is touched.
fn search_failed(item: &str, e: &str) -> String {
    format!("split: the search for open PRs naming {item} failed, nothing touched: {e}; re-run")
}

/// The open PRs among HITS, other than this landing's, whose first "Item:" line names the item.
fn others(c: &Ctx, hits: &[Value]) -> Vec<String> {
    hits.iter()
        .filter(|p| first_item(p) == c.item && !mine(c, p))
        .map(full)
        .collect()
}

fn search(c: &Ctx, store_ok: bool) -> open_prs::Ctx {
    open_prs::Ctx {
        pr_ref: c.bare_ref(),
        fj: c.fj.clone(),
        pub_dir: c.pub_dir.clone(),
        priv_dir: c.priv_dir.clone(),
        store_ok,
    }
}

/// The open PRs whose body may name the item (OWNER searches that Forgejo owner alone, ar-8123). A failed read runs again
/// with the PR store allowed only while the forgejo hold stands for this item, so its snapshot stands in for a Forgejo
/// that is down (ar-9975); that second run repeats the GitHub searches, a cost paid only in an outage.
fn naming(c: &Ctx, owner: Option<&str>) -> Result<Vec<Value>, String> {
    let read = |store_ok| {
        let mut live = Live::new(&c.fj, c.token.clone());
        open_prs::naming(&mut live, &search(c, store_ok), &c.item, owner)
    };
    read(false).or_else(|e| match hold::held(c, &hold::pair(), &[]) {
        Some(_) => read(true),
        None => Err(e),
    })
}

/// `<owner>/<repo>#<n>` of the open Forgejo .dotfiles-private PR whose first "Item:" line names the item, if any: the
/// overlay's other half. Forgejo only: the private repo lives there, under OWNER, its checkout's own, and GitHub's copy is
/// a mirror whose PR numbers differ.
pub fn item_pr(c: &Ctx, owner: &str) -> Result<Option<String>, String> {
    naming(c, Some(owner)).map(|hits| private_pr(&hits, &c.item).map(full))
}

/// The number of each open PR of REPO, the other dotfiles repo, whose first "Item:" line names the item, on the forge
/// that repo lives on.
pub(super) fn item_prs(c: &Ctx, repo: &str) -> Result<Vec<String>, String> {
    let hits = naming(c, None)?;
    let forge = if repo == ".dotfiles" { "gh" } else { "fj" };
    let of = half(&hits, &c.item, forge, repo);
    Ok(of.into_iter().map(|p| text(p, "number")).collect())
}

/// The first of HITS that is a Forgejo .dotfiles-private PR whose first "Item:" line names ITEM.
fn private_pr<'a>(hits: &'a [Value], item: &str) -> Option<&'a Value> {
    half(hits, item, "fj", ".dotfiles-private")
        .into_iter()
        .next()
}

/// The PRs among HITS of the repo named NAME on FORGE whose first "Item:" line names ITEM.
fn half<'a>(hits: &'a [Value], item: &str, forge: &str, name: &str) -> Vec<&'a Value> {
    let named = |p: &&Value| {
        let of = repo(p);
        let bare = of.rsplit_once('/').map_or("", |(_, r)| r);
        first_item(p) == item && text(p, "forge") == forge && bare.eq_ignore_ascii_case(name)
    };
    hits.iter().filter(named).collect()
}

/// The slug on a PR body's first "Item:" line, "" with none, as own_item reads it.
fn first_item(pr: &Value) -> String {
    let body = text(pr, "body").replace('\r', "");
    let line = body.lines().find_map(|l| l.strip_prefix("Item:"));
    let rest = line.unwrap_or("").trim_start_matches(' ');
    let slug = rest.split(char::is_whitespace).next();
    slug.unwrap_or("").to_string()
}

fn repo(pr: &Value) -> String {
    pr.dig(&["repository", "nameWithOwner"]).text()
}

fn full(pr: &Value) -> String {
    format!("{}#{}", repo(pr), text(pr, "number"))
}

/// PR is the one this landing merges.
fn mine(c: &Ctx, pr: &Value) -> bool {
    let forge = if c.fj.is_empty() { "gh" } else { "fj" };
    text(pr, "forge") == forge && full(pr).eq_ignore_ascii_case(&c.bare_ref())
}

/// Refuse a full landing while the PRs OPEN are, naming the way out: this PR --partial, then the others, the last with
/// the full flags.
fn stop(c: &Ctx, open: &[String], why: &str) -> Gate {
    let Some(first) = open.first() else {
        return Ok(());
    };
    let (pr, item, repo) = (&c.pr, &c.item, opt(" --repo ", &c.repo));
    let (of, n) = first.rsplit_once('#').unwrap_or((first, ""));
    // gate: al-split-gate
    die(format!("{} is open and {why}, which a full landing would close: land #{pr} --partial (agent-land {pr}{repo} --item {item} --partial), then {first} with the full flags (agent-land {n} --repo {of} --item {item}), any other listed first with --partial; if {first} is not {item}'s work, drop its \"Item: {item}\" line or its mention in the plan", open.join(" ")))
}

/// The item's own plan (the session plan one-shot writes, <plans store>/_live/<item>.md, and a --plan pointer stub) names
/// the PRs its work spans, and one still open on either forge refuses a full landing as an "Item:" line does, unless its
/// body's first "Item:" line names another item (that one is another item's work the plan only mentions). Only a ref
/// naming its repo counts: a bare #N is ambiguous across the repos one item spans, and the phase tick writes one from any
/// repo. The multi-phase plan an item's plan: names is not read, since its other phases' PRs are other items'. Why:
/// hc-730 closed on public #3979, landed without --partial, while Forgejo .dotfiles-private#1, which its plan named and
/// whose body had no "Item:" line, was still open (2026-11-30, ar-7466).
fn plan_prs(c: &Ctx, hits: &[Value]) -> Gate {
    let item = &c.item;
    let own = format!("{}/_live/{item}.md", c.plan_store);
    let real = |p: &str| std::fs::canonicalize(p).ok();
    let mut files: Vec<&str> = Vec::new();
    if Path::new(&own).is_file() {
        files.push(&own);
    }
    if !c.stub.is_empty() && real(&c.stub) != real(&own) {
        files.push(&c.stub);
    }
    let refs = refs(&plan_text(&files)?);
    if refs.is_empty() {
        return Ok(());
    }
    let named = files.join(" ");
    let list = Value::Arr(hits.to_vec()).to_json();
    let mut live = Live::new(&c.fj, String::new());
    let all = open_prs::listed(&mut live, &search(c, false), &list).or_else(|e| {
        hold::pair_held(c, &format!("listing open PRs for the refs {named} names"), "")?;
        // gate: al-split-gate
        die(format!("split: listing open PRs for the refs {named} names failed, nothing touched: {e}; re-run"))
    })?;
    let ours = |p: &Value| matches!(first_item(p), s if s.is_empty() || s == *item);
    let open: Vec<String> = all
        .iter()
        .filter(|p| !mine(c, p) && ours(p) && refs.iter().any(|r| names(r, &full(p))))
        .map(full)
        .collect();
    // gate: al-split-gate
    stop(
        c,
        &open,
        &format!("named by the plan {named}, so {item}'s work is not all landed"),
    )
}

/// The plan FILES as one text. A byte that is no UTF-8 (pasted log text) costs only itself, never the file's refs, and a
/// file that cannot be read refuses: skipped, an open PR it names would not stop the landing that closes the item.
fn plan_text(files: &[&str]) -> Gate<String> {
    let mut text = String::new();
    for f in files {
        match std::fs::read(f) {
            Ok(b) => text += &(String::from_utf8_lossy(&b) + "\n"),
            // gate: al-split-gate
            Err(e) => return die(format!("split: reading the plan {f} failed, so the PRs it names are unknown, nothing touched: {e}; re-run")),
        }
    }
    Ok(text)
}

/// The plan's REF names the PR FULL: owner/repo#N, repo#N, or the repo less its leading dot.
fn names(r: &str, full: &str) -> bool {
    let full = full.to_lowercase();
    let short = full.split_once('/').map_or(full.as_str(), |(_, s)| s);
    r == full || r == short || short.strip_prefix('.') == Some(r)
}

/// The PR refs TEXT names, lower case: owner/repo#N, repo#N (also written "repo #N", which "home-config #1665" is) and a
/// PR URL as owner/repo#N. A word before " #N" that is no repo of the owner matches no open PR, so prose ("landed as
/// #12") costs nothing.
fn refs(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text.lines().flat_map(line_refs).collect();
    out.sort();
    out.dedup();
    out
}

fn line_refs(line: &str) -> Vec<String> {
    let name = |ch: char| ch.is_ascii_alphanumeric() || "_.-".contains(ch);
    let digits = |s: &str| {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        s[..end].to_string()
    };
    let mut out = Vec::new();
    for (at, _) in line.match_indices('#') {
        let n = digits(&line[at + 1..]);
        let before = &line[..at];
        let before = before.strip_suffix(' ').unwrap_or(before);
        let start = before.rfind(|c: char| !name(c) && c != '/').map_or(0, |i| {
            i + before[i..].chars().next().map_or(1, char::len_utf8)
        });
        let parts: Vec<&str> = before[start..].split('/').collect();
        let whole = parts.iter().all(|p| !p.is_empty());
        if !n.is_empty() && whole && parts.len() <= 2 {
            out.push(format!("{}#{n}", parts.join("/")).to_lowercase());
        }
    }
    for (at, _) in line.match_indices("://") {
        let rest = line[at + 3..]
            .split(char::is_whitespace)
            .next()
            .unwrap_or("");
        let parts: Vec<&str> = rest.splitn(5, '/').collect();
        let [_, owner, repo, "pull" | "pulls", n] = parts[..] else {
            continue;
        };
        let n = digits(n);
        if !n.is_empty()
            && [owner, repo]
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(name))
        {
            out.push(format!("{owner}/{repo}#{n}").to_lowercase());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::Stop;
    use super::*;
    use fleet_base::json;

    fn pr(repo: &str, n: u32, forge: &str, body: &str) -> Value {
        json::parse(&format!(r#"{{"number":{n},"repository":{{"nameWithOwner":"{repo}"}},"body":"{body}","forge":"{forge}"}}"#)).unwrap()
    }

    #[test]
    fn a_prs_item_is_its_first_item_line() {
        let item = |b: &str| first_item(&pr("o/r", 1, "gh", b));
        assert_eq!(item(r"x\r\nItem:  a-1 \r\nItem: b"), "a-1");
        assert_eq!(item(r"see Item: a"), "");
        assert_eq!(item(r"Item:\nItem: b"), "");
    }

    #[test]
    fn the_private_half_is_the_forgejo_private_pr_naming_the_item() {
        let mine = pr("Me/.Dotfiles-Private", 7, "fj", "Item: a");
        let others = [
            pr("me/.dotfiles-private", 1, "gh", "Item: a"),
            pr("me/.dotfiles", 2, "fj", "Item: a"),
            pr("me/x.dotfiles-private", 3, "fj", "Item: a"),
            pr("me/.dotfiles-private", 4, "fj", "Item: ab"),
            pr("me/.dotfiles-private", 5, "fj", "see a"),
        ];
        assert!(private_pr(&others, "a").is_none());
        let hits = [&others[..], &[mine]].concat();
        assert_eq!(
            full(private_pr(&hits, "a").unwrap()),
            "Me/.Dotfiles-Private#7"
        );
        // the public half is the GitHub one, whatever Forgejo holds under that name
        let public = [&others[..], &[pr("org/.dotfiles", 8, "gh", "Item: a")]].concat();
        let of: Vec<_> = half(&public, "a", "gh", ".dotfiles")
            .into_iter()
            .map(full)
            .collect();
        assert_eq!(of, ["org/.dotfiles#8"]);
    }

    #[test]
    fn a_same_numbered_pr_on_the_other_forge_is_not_this_one() {
        let c = Ctx {
            pr_ref: "O/r#7".into(),
            ..Ctx::default()
        };
        assert!(mine(&c, &pr("o/r", 7, "gh", "")));
        assert!(!mine(&c, &pr("o/r", 7, "fj", "")));
        // ar-7279: on a Forgejo landing the fj PR is this one, and a gh PR of the same number names the item as another.
        let c = Ctx {
            pr_ref: "o/r#7".into(),
            fj: "forgejo.example/o/r".into(),
            item: "ship".into(),
            ..Ctx::default()
        };
        let hits = [
            pr("o/r", 7, "fj", "Item: ship"),
            pr("o/r", 7, "gh", "Item: ship"),
        ];
        assert_eq!(others(&c, &hits), ["o/r#7"]);
        assert!(mine(&c, &hits[0]) && !mine(&c, &hits[1]));
    }

    /// An adopted Forgejo PR's ref carries its host (ar-12883): the search asks for its owner, not the host, and the
    /// PR is still this landing's. NEGATIVE CONTROL: the host was searched as the owner, a Forgejo 400.
    #[test]
    fn a_host_prefixed_ref_searches_its_owner_and_is_still_this_pr() {
        let c = Ctx {
            pr_ref: "git.example/o/r#7".into(),
            fj: "git.example/o/r".into(),
            ..Ctx::default()
        };
        assert_eq!(search(&c, false).pr_ref, "o/r#7");
        assert!(mine(&c, &pr("o/r", 7, "fj", "")));
        let bare = Ctx {
            pr_ref: "o/r#7".into(),
            ..Ctx::default()
        };
        assert_eq!(bare.bare_ref(), "o/r#7");
    }

    /// ar-7279: an open PR whose first "Item:" line names the item stops a full landing, naming #42 --partial first and
    /// the other with the full flags. NEGATIVE CONTROL: one naming another item, or this PR, stops nothing.
    #[test]
    fn an_open_pr_naming_the_item_stops_a_full_landing_with_the_way_out() {
        let c = Ctx {
            pr: "42".into(),
            pr_ref: "o/r#42".into(),
            fj: "forgejo.example/o/r".into(),
            item: "ship".into(),
            ..Ctx::default()
        };
        let hits = [
            pr("o/p", 57, "fj", "Item: ship"),
            pr("o/r", 42, "fj", "Item: ship"),
            pr("o/q", 9, "fj", "Item: other"),
        ];
        let open = others(&c, &hits);
        assert_eq!(open, ["o/p#57"]);
        let Err(Stop::Die(why)) = stop(&c, &open, "names ship") else {
            panic!("a full landing went on")
        };
        assert!(why.starts_with("o/p#57 is open and names ship, which a full landing would close: land #42 --partial (agent-land 42 --item ship --partial), then o/p#57 with the full flags (agent-land 57 --repo o/p --item ship)"), "{why}");
        assert!(others(&c, &hits[1..]).is_empty());
        assert!(stop(&c, &[], "names ship").is_ok());
    }

    /// ar-7279: a --partial landing skips the split gate before any search (a search here would reach the live forge).
    #[test]
    fn a_partial_landing_runs_no_search() {
        let c = Ctx {
            partial: true,
            pr_ref: "o/r#42".into(),
            fj: "forgejo.example/o/r".into(),
            item: "ship".into(),
            ..Ctx::default()
        };
        assert_eq!(gate(&c, false), Ok(Vec::new()));
    }

    /// ar-7279: a failed search (GitHub's rate limit on a Forgejo landing) stops the landing, touching nothing.
    #[test]
    fn a_failed_search_names_its_error_and_touches_nothing() {
        assert_eq!(
            search_failed("ship", "gh: API rate limit exceeded (HTTP 403)"),
            "split: the search for open PRs naming ship failed, nothing touched: gh: API rate limit exceeded (HTTP 403); re-run"
        );
    }

    #[test]
    fn a_plan_with_a_stray_byte_keeps_its_refs_and_one_unread_refuses() {
        let s = fleet_base::test_util::Scratch::new("gate-split");
        let plan = s.0.join("plan.md").to_string_lossy().to_string();
        std::fs::write(&plan, b"caf\xe9 log\nhome-config #1665\n").unwrap();
        assert_eq!(refs(&plan_text(&[&plan]).unwrap()), ["home-config#1665"]);
        let gone = format!("{plan}.gone");
        assert!(matches!(plan_text(&[&plan, &gone]), Err(Stop::Die(why)) if why.contains(&gone)));
    }

    #[test]
    fn a_plan_names_a_pr_by_repo_or_url_and_never_by_a_bare_number() {
        let got = refs("home-config #1665, O/R#2 (.dotfiles-private#3) #4\nhttps://h.x/o/p/pulls/5/files and a/b/c#6");
        assert_eq!(
            got,
            [".dotfiles-private#3", "home-config#1665", "o/p#5", "o/r#2"]
        );
        assert!(names("dotfiles#3", "Me/.dotfiles#3"));
        assert!(names("o/r#2", "O/r#2") && !names("r#2", "o/r#22"));
    }
}
