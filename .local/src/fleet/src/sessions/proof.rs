//! Whose a PR is and what holds it: a plan's `## Phases` naming it, the session that opened or
//! pushed it (`pr_made_here`), and the second agent's validate verdict on its head (`validate_hold`,
//! `validate_failed_here`), read as agent-land's validate gate reads them.

use super::git::{self, Base};
use super::prs_store::{field, values};
use crate::ancestry::adds_only_merges;
use crate::plans;
use fleet_base::ere::re_quote;
use fleet_base::ere::Ere;
use fleet_base::json::each_strict;
use fleet_base::json::{self, Value};
use std::io::{BufRead, BufReader};
use std::path::Path;

/// The `## Phases` lines of the plan file (`plans::section_lines`), none for `-` or a file it
/// cannot read.
fn plan_phases(plan: &str) -> Vec<String> {
    (plan != "-")
        .then(|| plans::read(plan))
        .flatten()
        .map_or_else(Vec::new, |t| {
            plans::section_lines(&t)
                .into_iter()
                .map(str::to_string)
                .collect()
        })
}

/// The regex of `#n` named bare (not `<repo>#n`).
fn bare_ref(n: &str) -> Ere {
    Ere::new(&format!("(^|[^A-Za-z0-9_./-])#{}([^0-9]|$)", re_quote(n)))
}

/// The plan's `## Phases` section names `#n` bare; `-` is no plan.
pub fn phases_name(plan: &str, n: &str) -> bool {
    let re = bare_ref(n);
    plan_phases(plan).iter().any(|l| re.is_match(l))
}

/// The PRs of `list` (`#7,#9`, or `-`) that any of `plans` names in its Phases, else `-`. Several
/// plan files are one plan under other names (a copy, a pointer's canonical).
pub fn landed_named(list: &str, plans: &[String]) -> String {
    let phases: Vec<String> = plans.iter().flat_map(|p| plan_phases(p)).collect();
    let named: Vec<&str> = list
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|n| !n.is_empty())
        .filter(|n| {
            let re = bare_ref(n.strip_prefix('#').unwrap_or(n));
            phases.iter().any(|l| re.is_match(l))
        })
        .collect();
    if named.is_empty() {
        "-".into()
    } else {
        named.join(",")
    }
}

/// What a session says of PR `n` of the checkout `dir`: its PR branch, its `session_prs` JSON,
/// its transcript, its plan (`-` for none), and the plans of the other windows in its worktree,
/// one a line.
pub struct Claim<'a> {
    pub dir: &'a str,
    pub n: &'a str,
    pub branch: &'a str,
    pub prs: &'a str,
    pub transcript: &'a str,
    pub plan: &'a str,
    pub others: &'a str,
}

/// The session opened or merged `n` of `repo`, by its `session_prs` (a Forgejo repo's host
/// dropped, since a clone's origin names only owner/repo). Any item jq could not read is a no.
fn opened_here(prs: &str, repo: &str, n: &str) -> bool {
    let (Some(list), Some(n)) = (json::parse(prs), json::parse(n)) else {
        return false;
    };
    let Ok(items) = each_strict(&list) else {
        return false;
    };
    let repo = repo.to_ascii_lowercase();
    for pr in items {
        let Some(r) = field(pr, "repo").ok().and_then(Value::as_str) else {
            return false;
        };
        let r = r.to_ascii_lowercase();
        let parts: Vec<&str> = r.split('/').collect();
        if parts[parts.len().saturating_sub(2)..].join("/") == repo && pr.at("number") == &n {
            return true;
        }
    }
    false
}

/// The transcript holds the PR's URL, or pushed `branch` (the command, or git's `-> <branch>`
/// line for a bare `git push`). Read a line at a time to the first hit: a transcript runs to tens
/// of MB.
fn transcript_holds(c: &Claim, repo: &str) -> bool {
    let url = (!repo.is_empty()).then(|| {
        let pat = format!(
            "github\\.com/{}/pull/{}([^0-9]|$)",
            re_quote(repo),
            re_quote(c.n)
        );
        Ere::icase(&pat)
    });
    let push = (c.branch != "-").then(|| {
        let pat = format!(
            "(git push[^\"]*( |:|refs/heads/)| -> ){}([^A-Za-z0-9._/-]|$)",
            re_quote(c.branch)
        );
        Ere::new(&pat)
    });
    if url.is_none() && push.is_none() {
        return false;
    }
    let Ok(f) = std::fs::File::open(c.transcript) else {
        return false;
    };
    let hit = |re: &Option<Ere>, l: &str| re.as_ref().is_some_and(|r| r.is_match(l));
    BufReader::new(f)
        .split(b'\n')
        .map_while(Result::ok)
        .any(|b| {
            let l = String::from_utf8_lossy(&b);
            let l = l.strip_suffix('\r').unwrap_or(&l);
            hit(&url, l) || hit(&push, l)
        })
}

/// This session made the PR: its plan's Phases name it, it opened or merged it, or, when no other
/// window's plan names it, its transcript holds the PR's URL or its push. A PR belongs to the
/// plan it served: worktrees and branch names are shared and recycled, and a session that reads
/// another window's PR holds it in its transcript (ar-492).
pub fn pr_made_here(c: &Claim) -> bool {
    let repo = git::origin_repo(c.dir);
    if phases_name(c.plan, c.n) || opened_here(c.prs, &repo, c.n) {
        return true;
    }
    // The same plan under another account's plans dir is this plan, not another window's.
    let base = |p: &str| p.rsplit('/').next().unwrap_or_default().to_string();
    let mine = base(c.plan);
    let other = c
        .others
        .lines()
        .any(|o| !o.is_empty() && base(o) != mine && phases_name(o, c.n));
    !other && transcript_holds(c, &repo)
}

/// The record's slug is one of `set` (`,a,b,`); Err where jq's test errors (a slug it cannot add
/// to a string, a record that is not an object).
fn in_set(rec: &Value, set: &str) -> Result<bool, ()> {
    match field(rec, "slug").map_err(|_| ())? {
        Value::Str(x) => Ok(set.contains(&format!(",{x},"))),
        Value::Null => Ok(set.contains(",,")),
        _ => Err(()),
    }
}

/// The record is tagged `validate` (`tags` a list or one string of words).
fn validate_tagged(rec: &Value) -> Result<bool, ()> {
    let tags = match rec.or("tags", &Value::Str(String::new())) {
        Value::Arr(a) => {
            let words: Result<Vec<String>, ()> = a
                .iter()
                .map(|t| match t {
                    Value::Arr(_) | Value::Obj(_) => Err(()),
                    t => Ok(json::join_cell(t)),
                })
                .collect();
            words?.join(" ")
        }
        t => t.text(),
    };
    Ok(tags.split_whitespace().any(|w| w == "validate"))
}

/// One of the items `slugs` (a comma list, `-` for none) is a validate item that records a fail
/// verdict, in the queue lines `q`. Its verdict_head is not compared: a push after the fail is a
/// new head, reviewed by a new validate item.
pub fn validate_failed_here(q: &str, slugs: &str) -> bool {
    validate_item_here(q, slugs, |rec| rec.at("verdict").as_str() == Some("fail"))
}

/// One of the items `slugs` is a validate item whose `review_pr` is PR number `n`, whatever its
/// verdict: this session reviews that PR, whose head it must not move (ar-10712).
pub fn validate_reviews(q: &str, slugs: &str, n: &str) -> bool {
    validate_item_here(q, slugs, |rec| {
        rec.at("review_pr")
            .as_str()
            .is_some_and(|r| r.rsplit_once('#').is_some_and(|(_, m)| m == n))
    })
}

/// One of the items `slugs` (`-` for none) is a validate item that `pick` accepts, in the queue lines `q`;
/// an unreadable line reads no.
fn validate_item_here(q: &str, slugs: &str, pick: impl Fn(&Value) -> bool) -> bool {
    if slugs == "-" {
        return false;
    }
    let set = format!(",{slugs},");
    for r in json::stream(q) {
        let Ok((rec, _)) = r else {
            return false;
        };
        let hit =
            in_set(&rec, &set).and_then(|yes| Ok(yes && validate_tagged(&rec)? && pick(&rec)));
        match hit {
            Ok(true) => return true,
            Ok(false) => {}
            Err(()) => return false,
        }
    }
    false
}

/// A PR head and the clone that holds it (`-` for none), and how to find that clone's base.
pub struct Head<'a> {
    pub oid: &'a str,
    pub clone: &'a str,
    pub base: &'a Base<'a>,
}

/// The validate item of the first of `slugs` with one, and that item's record.
fn validate_of<'a>(all: &'a [Value], set: &str) -> Option<(&'a Value, &'a Value)> {
    let empty = Value::Str(String::new());
    let mut v = None;
    for rec in all {
        if in_set(rec, set).ok()? {
            // `.validate // "" | select(. != "")`
            let x = rec.at("validate");
            if x.truthy() && x != &empty {
                v = Some(x);
                break;
            }
        }
    }
    let v = v?;
    // A review filed again on the same head keeps its slug, so a live record speaks over a ruled one.
    let mut named = None;
    for rec in all {
        if field(rec, "slug").ok()? != v {
            continue;
        }
        let state = rec.at("state").as_str().unwrap_or_default();
        if crate::queue::store::ACTIVE.contains(&state) {
            return Some((v, rec));
        }
        named = named.or(Some(rec));
    }
    named.map(|rec| (v, rec))
}

/// What agent-land's validate gate would say of this head: `failed <slug>` when the item's
/// validate item (its `validate:`) records a fail verdict that covers it, `<slug>, a second agent's
/// review` while that item is live on it and has not landed it (a pass included), else None.
/// The live states follow the validate gate's; change them together. A `--body-only` fail reads failed
/// here until agent-land next runs and files the review again: a pass reads no PR body.
pub fn validate_hold(q: &str, slugs: &str, h: &Head) -> Option<String> {
    if [slugs, h.oid].iter().any(|s| s.is_empty() || *s == "-") {
        return None;
    }
    let all = values(q).ok()?;
    let (v, rec) = validate_of(&all, &format!(",{slugs},"))?;
    let dash = Value::Str("-".into());
    let v = json::tsv_cell(v).ok()?;
    let vd = json::tsv_cell(rec.or("verdict", &dash)).ok()?;
    let vh = json::tsv_cell(rec.or("verdict_head", &dash)).ok()?;
    let st = json::tsv_cell(rec.at("state")).ok()?;
    if vd == "fail" && head_covers(h, &vh) {
        return Some(format!("failed {v}"));
    }
    let live = crate::queue::store::ACTIVE.contains(&st.as_str());
    let sha = v.rsplit('-').next().unwrap_or_default();
    (live && vd != "fail" && head_covers(h, sha)).then(|| format!("{v}, a second agent's review"))
}

/// The first ask that holds the PR's item: an ask the item waits on (its `ask:` field or an ask gate
/// tag; never `merge_ask`, whose answer is the approval to land) that is answered. Its answer is the
/// human's word on a hold or a choice the session has not carried out, so a green PR is no one's to
/// nudge to merge (ar-12811: #7677 sat green, held by answered ask eD0bNA until #6928, and was nudged
/// twice). A live item only, and an answer given after its start; a pending ask reads NEEDS before any PR fact. `slugs` is the row's
/// comma list of items, `ask_root` the asks store.
pub fn ask_hold(q: &str, slugs: &str, ask_root: &Path) -> Option<String> {
    if slugs.is_empty() || slugs == "-" {
        return None;
    }
    let all = values(q).ok()?;
    let set = format!(",{slugs},");
    all.iter()
        .filter(|rec| in_set(rec, &set).unwrap_or(false))
        .filter(|rec| {
            let st = rec.at("state").as_str().unwrap_or_default();
            crate::queue::store::ACTIVE.contains(&st)
        })
        .find_map(|rec| {
            // An answer that came before the item's start released it (a start gate) or was acted on:
            // only one that arrived while the item ran is a hold it has not yet carried out.
            let started =
                fleet_base::clock::epoch_of(rec.at("started").as_str().unwrap_or_default());
            crate::queue::asks::item_asks_held(rec)
                .into_iter()
                .find_map(|id| {
                    let ask = crate::queue::asks::read(ask_root, &id)?;
                    let at = fleet_base::clock::epoch_of(ask.get("answered_at"))?;
                    (ask.get("status") == "answered" && at > started?)
                        .then(|| format!("ask {id}, answered"))
                })
        })
}

/// The head's clone, None for none.
fn clone_of<'a>(h: &Head<'a>) -> Option<&'a str> {
    Some(h.clone).filter(|c| !c.is_empty() && *c != "-")
}

/// `adds_only_merges` of the head in its clone, over that clone's base. A clone that lacks either
/// commit, or no clone, covers only the head itself.
fn head_covers(h: &Head, sha: &str) -> bool {
    if sha.is_empty() || sha == "-" {
        return false;
    }
    if h.oid.starts_with(sha) {
        return true;
    }
    clone_of(h).is_some_and(|c| adds_only_merges(c, h.oid, sha, || git::default_base(c, h.base)))
}

/// The numbers of the PRs of `repo` (`owner/repo`, case-blind) a session owns, ascending and once
/// each: recorded on one of its items, comma list `own`, as `pr:` or `open_pr:` (queue lines `q`),
/// or opened by its transcript (`session_prs`, collect's JSON array of `{repo, number}`). Stacked
/// PRs of two sessions share commits, so a HEAD on the shared part is held by both, and only this
/// says whose it is: pr_of_head reads a PR from these first (ar-10315: dotfiles-agent-20 at
/// 52577d3b, under its own #6164 and agent-31's older #6145, read #6145's red and conflicts and
/// was nudged for them). A PR only the transcript names, and a live item of another session records,
/// is that session's: a session that left a shared branch kept it by transcript and read it as work
/// left here, so its close verdict stayed keep (ar-12712: agent-8 P239 on #7589, agent-33's).
pub fn own_prs(q: &str, own: &str, session_prs: &str, repo: &str) -> Vec<u64> {
    let (own, repo) = (format!(",{own},"), repo.to_lowercase());
    let mut refs: Vec<String> = Vec::new();
    for v in super::facts::values(q) {
        let slug = v.at("slug").as_str().unwrap_or("");
        if slug.is_empty() || !own.contains(&format!(",{slug},")) {
            continue;
        }
        for k in ["open_pr", "pr"] {
            if !matches!(v.at(k), Value::Null) {
                refs.extend(v.at(k).text().split(' ').map(str::to_string));
            }
        }
    }
    let live_elsewhere: Vec<String> = super::facts::values(q)
        .into_iter()
        .filter(|v| {
            let slug = v.at("slug").as_str().unwrap_or("");
            !slug.starts_with("validate-")
                && !own.contains(&format!(",{slug},"))
                && v.at("state")
                    .as_str()
                    .is_some_and(|s| crate::queue::store::ACTIVE.contains(&s))
        })
        .flat_map(|v| {
            let both = format!("{} {}", v.at("open_pr").text(), v.at("pr").text());
            both.split(' ').map(str::to_lowercase).collect::<Vec<_>>()
        })
        .collect();
    for v in super::facts::values(session_prs) {
        for p in v.items() {
            let r = format!("{}#{}", p.at("repo").text(), p.at("number").text());
            if refs.iter().any(|o| o.eq_ignore_ascii_case(&r))
                || !live_elsewhere.contains(&r.to_lowercase())
            {
                refs.push(r);
            }
        }
    }
    let mut out: Vec<u64> = refs
        .iter()
        .filter_map(|r| r.rsplit_once('#'))
        .filter(|(r, _)| r.to_lowercase() == repo)
        .filter_map(|(_, n)| n.parse().ok())
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_review_filed_again_on_one_head_reads_live_not_failed() {
        let q = concat!(
            r#"{"slug":"a","state":"running","validate":"validate-a-abc"}"#,
            "\n",
            r#"{"slug":"validate-a-abc","state":"done","verdict":"fail","verdict_head":"abc"}"#,
            "\n",
            r#"{"slug":"validate-a-abc","state":"queued"}"#,
        );
        let base = Base {
            cache: "",
            main_cache: "",
            ttl: 0,
        };
        let head = Head {
            oid: "abc",
            clone: "-",
            base: &base,
        };
        let got = validate_hold(q, "a", &head);
        assert_eq!(
            got.as_deref(),
            Some("validate-a-abc, a second agent's review")
        );
    }
    use fleet_base::test_util::{write, Scratch};

    const PLAN: &str = "# p\n## Goal\n#7 here is not phases\n## Phases\n- [x] P1 #12 landed\n- [ ] other/repo#30\n## Results (#40)\n#41 after\n";

    #[test]
    fn a_plan_names_a_pr_bare_in_its_phases_only() {
        let s = Scratch::new("proof-phases");
        let p = s.0.join("plan.md");
        write(&p, PLAN);
        let p = p.display().to_string();
        assert!(phases_name(&p, "12"));
        assert!(!phases_name(&p, "1"), "a prefix of a number");
        assert!(!phases_name(&p, "7"), "outside the section");
        assert!(!phases_name(&p, "30"), "repo#30 is another repo's");
        assert!(!phases_name(&p, "40"), "the heading that ends the section");
        assert!(!phases_name(&p, "41"));
        assert!(!phases_name("-", "12") && !phases_name("/nonexistent", "12"));
        assert_eq!(landed_named("#7,#12", std::slice::from_ref(&p)), "#12");
        assert_eq!(landed_named("#7", &["-".into(), p]), "-");
        assert_eq!(landed_named("-", &[]), "-");
    }

    #[test]
    fn landed_named_keeps_the_prs_any_of_the_plans_names_in_its_phases() {
        let s = Scratch::new("proof-landed-named");
        let (plan, other) = (s.0.join("plan.md"), s.0.join("other.md"));
        write(
            &plan,
            "# Plan\n\n## Phases\n\n- [x] Phase 1: scoring (#875)\n- [x] Phase 2: docs (o/r#42, #43)\n- [ ] Phase 3: rollout\n\n## Results\n",
        );
        write(&other, "# Plan\n\nIgnored prose names #2118.\n");
        let path = |p: &std::path::Path| p.display().to_string();
        let plan = vec![path(&plan)];
        assert_eq!(landed_named("#2118", &plan), "-");
        assert_eq!(
            landed_named("#2118,#875,#42", &plan),
            "#875",
            "a cross-repo o/r#42 is not this repo's #42"
        );
        assert_eq!(landed_named("#87", &plan), "-", "#875 is not #87");
        let several = ["-".into(), path(&s.0.join("missing.md")), plan[0].clone()];
        assert_eq!(landed_named("#43", &several), "#43");
        assert_eq!(
            landed_named("#2118", &[path(&other)]),
            "-",
            "no Phases section"
        );
    }

    fn claim<'a>(t: &'a str, plan: &'a str, prs: &'a str, others: &'a str) -> Claim<'a> {
        Claim {
            dir: "",
            n: "12",
            branch: "feat/x",
            prs,
            transcript: t,
            plan,
            others,
        }
    }

    #[test]
    fn a_pr_is_made_here_by_the_plan_the_session_prs_or_the_transcript() {
        let s = Scratch::new("proof-made");
        let (p, o, t) = (
            s.0.join("a/plan.md"),
            s.0.join("other.md"),
            s.0.join("t.jsonl"),
        );
        write(&p, PLAN);
        write(&o, "## Phases\n- [x] #12\n");
        write(&t, "{\"cmd\":\"git push -u origin feat/x\"}\n");
        let (p, o, t) = (
            p.display().to_string(),
            o.display().to_string(),
            t.display().to_string(),
        );
        assert!(
            pr_made_here(&claim("/none", &p, "[]", "")),
            "the plan names it"
        );
        assert!(
            pr_made_here(&claim(&t, "-", "[]", "")),
            "the transcript pushed the branch"
        );
        assert!(
            !pr_made_here(&claim(&t, "-", "[]", &o)),
            "another window's plan names it"
        );
        let same = s.0.join("b/plan.md");
        write(&same, "## Phases\n- [x] #12\n");
        let same = same.display().to_string();
        assert!(
            pr_made_here(&claim(&t, "a/plan.md", "[]", &same)),
            "the same plan elsewhere"
        );
        let mut c = claim(&t, "-", "[]", "");
        c.branch = "feat/xy";
        assert!(!pr_made_here(&c), "a longer branch is another branch");
        c.branch = "-";
        assert!(!pr_made_here(&c));
        assert!(!opened_here("[1]", "", "12") && !opened_here("{", "", "12"));
        assert!(opened_here(
            r#"[{"repo":"host/O/R","number":12}]"#,
            "o/r",
            "12"
        ));
        assert!(!opened_here(r#"[{"repo":"o/r","number":13}]"#, "o/r", "12"));
    }

    #[test]
    fn a_validate_item_fails_or_holds_the_items_it_reviews() {
        let q = concat!(
            r#"{"slug":"ar-1","validate":"validate-ar-1-abc123"}"#,
            "\n",
            r#"{"slug":"validate-ar-1-abc123","tags":"x validate","verdict":"fail","verdict_head":"abc123"}"#,
            "\n",
        );
        assert!(validate_failed_here(q, "validate-ar-1-abc123,b"));
        assert!(!validate_failed_here(q, "ar-1") && !validate_failed_here(q, "-"));
        assert!(
            !validate_failed_here("[1]\n", "a"),
            "a record that is no object"
        );
        let tagged = r#"{"slug":"v","tags":["validate",1],"verdict":"fail"}"#;
        assert!(validate_failed_here(tagged, "v"));
        // any verdict or none, but only the PR it reviews (ar-10712)
        let pending = r#"{"slug":"v","tags":"validate","review_pr":"o/r#9"}"#;
        assert!(validate_reviews(pending, "v", "9") && !validate_failed_here(pending, "v"));
        assert!(!validate_reviews(pending, "v", "19") && !validate_reviews(pending, "v", "-"));
        assert!(
            !validate_reviews(q, "validate-ar-1-abc123", "9"),
            "no review_pr"
        );
        assert!(!validate_reviews(pending, "ar-1", "9") && !validate_reviews(pending, "-", "9"));
        assert!(!validate_failed_here(
            r#"{"slug":"v","tags":[[1]],"verdict":"fail"}"#,
            "v"
        ));
        let base = Base {
            cache: "",
            main_cache: "",
            ttl: 0,
        };
        let h = |oid| Head {
            oid,
            clone: "-",
            base: &base,
        };
        assert_eq!(
            validate_hold(q, "ar-1", &h("abc123ff")).as_deref(),
            Some("failed validate-ar-1-abc123")
        );
        assert_eq!(
            validate_hold(q, "ar-1", &h("ffff")),
            None,
            "another head, no clone to compare"
        );
        let live = q.replace(r#""verdict":"fail","#, r#""state":"running","#);
        assert_eq!(
            validate_hold(&live, "ar-1", &h("abc1234")).as_deref(),
            Some("validate-ar-1-abc123, a second agent's review")
        );
        assert_eq!(
            validate_hold(&format!("{q}{{"), "ar-1", &h("abc123")),
            None,
            "unreadable lines"
        );
        assert_eq!(validate_hold(q, "-", &h("abc123")), None);
    }

    #[test]
    fn own_prs_reads_the_rows_items_and_transcript_in_the_clones_repo_only() {
        let q = concat!(
            r#"{"slug":"s1","pr":"O/C#11"}"#,
            "\n",
            r#"{"slug":"s2","open_pr":"o/c#10","pr":"other/r#11 o/c#9"}"#,
            "\n",
            r#"{"slug":"x","pr":"o/c#12"}"#,
            "\n",
        );
        assert_eq!(own_prs(q, "s1", "[]", "o/c"), [11]);
        let t = r#"[{"repo":"o/c","number":13},{"repo":"other/r","number":14}]"#;
        assert_eq!(own_prs(q, "s2", t, "O/C"), [9, 10, 13]);
        assert_eq!(own_prs(q, "s1,s2", "", "o/c"), [9, 10, 11]);
        assert!(
            own_prs(q, "-", "[]", "o/c").is_empty(),
            "no item, no transcript PR"
        );
        assert!(
            own_prs(q, "s1", "[]", "").is_empty(),
            "no origin repo owns nothing"
        );
    }

    /// ar-12712: a PR the transcript names and a live item of another session records is not this
    /// session's; one its own item records, or no live item records, stays.
    #[test]
    fn own_prs_drops_a_transcript_pr_another_sessions_live_item_holds() {
        let q = concat!(
            r#"{"slug":"s8","state":"done","pr":"o/c#20"}"#,
            "\n",
            r#"{"slug":"s33","state":"running","open_pr":"O/C#7589"}"#,
            "\n",
            r#"{"slug":"old","state":"done","pr":"o/c#21"}"#,
            "\n",
            r#"{"slug":"validate-s8-abc","state":"queued","pr":"o/c#22"}"#,
            "\n",
        );
        let t = r#"[{"repo":"o/c","number":22},{"repo":"o/c","number":7589},{"repo":"o/c","number":20},{"repo":"o/c","number":21}]"#;
        assert_eq!(
            own_prs(q, "s8", t, "o/c"),
            [20, 21, 22],
            "a validate helper item holding a PR is no other session"
        );
        assert_eq!(
            own_prs(q, "s8,s33", t, "o/c"),
            [20, 21, 22, 7589],
            "negative control: its own live item keeps it"
        );
    }

    /// `pr_made_here <clone> 875 feat/x <prs> <transcript> <plan> [others]` as the bats cases
    /// called it, on a clone whose origin is github.com/O/R.
    struct Made {
        s: Scratch,
        dir: String,
    }

    impl Made {
        fn new(name: &str) -> Self {
            let s = Scratch::new(name);
            let dir =
                crate::sessions::fills::tests::clone_of(&s.0, "r", "https://github.com/O/R.git");
            Made { s, dir }
        }
        fn path(&self, rel: &str) -> String {
            self.s.0.join(rel).display().to_string()
        }
        /// Writes `rel` and returns its path.
        fn file(&self, rel: &str, body: &str) -> String {
            write(&self.s.0.join(rel), body);
            self.path(rel)
        }
        /// `plan.md` with a `## Phases` checklist of `lines`.
        fn plan(&self, lines: &[&str]) -> String {
            self.file(
                "plan.md",
                &format!("# Plan\n\n## Phases\n\n{}\n", lines.join("\n")),
            )
        }
        fn transcript(&self, body: &str) -> String {
            self.file("t.jsonl", &format!("{body}\n"))
        }
        fn made(&self, prs: &str, t: &str, plan: &str, others: &str) -> bool {
            pr_made_here(&Claim {
                dir: &self.dir,
                n: "875",
                branch: "feat/x",
                prs,
                transcript: t,
                plan,
                others,
            })
        }
    }

    #[test]
    fn pr_made_here_its_own_pr_by_session_prs_plan_phases_url_or_a_push_of_the_branch_nothing_else()
    {
        // ar-455
        let m = Made::new("proof-ar455");
        let t = m.transcript(r#"{"type":"user","message":{"content":"nothing about it"}}"#);
        let plan = m.plan(&["- [x] Phase 1: work (#8750)"]);
        assert!(!m.made("[]", &t, &plan, ""));
        assert!(m.made(r#"[{"repo":"o/r","number":875}]"#, &t, "-", ""));
        assert!(!m.made(r#"[{"repo":"o/other","number":875}]"#, &t, "-", ""));
        let plan = m.plan(&["- [x] Phase 1: work (o/other#875)"]);
        assert!(!m.made("[]", &t, &plan, ""));
        let plan = m.plan(&["- [x] Phase 1: work (#875)"]);
        assert!(m.made("[]", &t, &plan, ""));
        let t = m.transcript(
            r#"{"content":"see https://github.com/o/r/pull/8750 and https://github.com/o/r2/pull/875"}"#,
        );
        assert!(!m.made("[]", &t, "-", ""));
        let t = m.transcript(r#"{"content":"opened https://github.com/o/r/pull/875"}"#);
        assert!(m.made("[]", &t, "-", ""));
        let t = m.transcript(r#"{"input":{"command":"git push -u origin feat/xy"}}"#);
        assert!(!m.made("[]", &t, "-", ""));
        // a pull, not a push
        let t = m.transcript(r#"{"content":"   abc..def  feat/x -> origin/feat/x"}"#);
        assert!(!m.made("[]", &t, "-", ""));
        // a bare git push: the -> line, here split by a JSON \n
        let t = m.transcript(
            r#"{"content":"To github.com:o/r.git\n * [new branch]      HEAD -> feat/x\n"}"#,
        );
        assert!(m.made("[]", &t, "-", ""));
        for c in [
            "git push -u origin feat/x",
            "git push origin HEAD:feat/x",
            "git push origin refs/heads/feat/x",
        ] {
            let t = m.transcript(&format!(r#"{{"input":{{"command":"{c}"}}}}"#));
            assert!(m.made("[]", &t, "-", ""), "{c}");
        }
    }

    #[test]
    fn pr_made_here_a_pr_another_windows_plan_names_served_that_plan_unless_this_plan_names_it_too()
    {
        // ar-492: calm-lagoon ran `gh pr view` on velvet-pine's #875 and once pushed the recycled branch name.
        let m = Made::new("proof-ar492");
        let t = m.transcript(concat!(
            r#"{"content":"https://github.com/o/r/pull/875"}"#,
            "\n",
            r#"{"input":{"command":"git push -u origin feat/x"}}"#,
        ));
        let velvet = m.file("b/velvet.md", "# v\n\n## Phases\n- [x] 5 FreqAI (#875)\n");
        let plan = m.plan(&["- [x] Phase 1: costs (#20)", "- [ ] Phase 2: walk-forward"]);
        assert!(!m.made("[]", &t, &plan, &velvet));
        // Opening or merging it is this session's own act: no other plan overrides that.
        assert!(m.made(r#"[{"repo":"o/r","number":875}]"#, &t, &plan, &velvet));
        // Another plan naming #8750, or none at all, leaves the session's own evidence standing.
        m.file("b/velvet.md", "# v\n\n## Phases\n- [x] 5 FreqAI (#8750)\n");
        assert!(m.made("[]", &t, &plan, &velvet));
        assert!(m.made("[]", &t, &plan, ""));
        // Its own plan naming #875 wins.
        m.file("b/velvet.md", "# v\n\n## Phases\n- [x] 5 FreqAI (#875)\n");
        let plan = m.plan(&["- [x] Phase 1: costs (#875)"]);
        assert!(m.made("[]", &t, &plan, &velvet));
        // A plan with this plan's file name under another dir is its account copy: no veto, even when
        // only the copy has #875 ticked; with no plan of its own the other window's plan vetoes.
        let copy = m.file("a/plan.md", "# v\n\n## Phases\n- [x] 5 FreqAI (#875)\n");
        let plan = m.plan(&["- [ ] Phase 1: costs"]);
        assert!(m.made("[]", &t, &plan, &copy));
        assert!(!m.made("[]", &t, "-", &copy));
    }

    /// An item with no validate item, or an empty one, leaves the next of the row's items to name it.
    #[test]
    fn the_first_item_that_names_a_validate_item_speaks_for_the_row() {
        let all: Vec<Value> = [
            r#"{"slug":"none","state":"running"}"#,
            r#"{"slug":"empty","validate":""}"#,
            r#"{"slug":"a","validate":"v-a"}"#,
            r#"{"slug":"v-a","state":"done","n":1}"#,
            r#"{"slug":"v-a","state":"done","n":2}"#,
        ]
        .iter()
        .filter_map(|l| json::parse(l))
        .collect();
        let (v, rec) = validate_of(&all, ",none,empty,a,").unwrap();
        assert_eq!(v.as_str(), Some("v-a"));
        assert_eq!(
            rec.at("n").text(),
            "1",
            "the first ruled record, none being live"
        );
        assert!(validate_of(&all, ",none,empty,").is_none());
        assert!(validate_of(&all[..3], ",a,").is_none(), "no such item");
    }

    #[test]
    fn a_head_has_a_clone_unless_it_is_empty_or_a_dash() {
        let base = Base {
            cache: "",
            main_cache: "",
            ttl: 0,
        };
        let of = |clone| {
            clone_of(&Head {
                oid: "abc",
                clone,
                base: &base,
            })
            .map(str::to_string)
        };
        assert_eq!(of("/c").as_deref(), Some("/c"));
        assert_eq!(of(""), None);
        assert_eq!(of("-"), None);
    }
}
