//! The cross-repo open-PR search a full landing runs before it closes an item: `agent-land store
//! open-prs-naming` (split_gate, the overlay gate) and `open-prs-listed` (plan_pr_gate). Each answers
//! in gh's search shape (`number`, `repository.nameWithOwner`, `body`, `forge`: gh or fj), first row
//! kept on a repeat. GitHub is read through `gh search prs`; Forgejo, which has no body search a script
//! can trust (its keyword index may be off), lists every open PR of the owner through agent-core's
//! forge client and the gates read the bodies themselves.
//!
//! Why each piece is here:
//! - Both forges are read on a landing from either one. The private repo moved to Forgejo, and public
//!   #4351 closed ar-7141 while private #103 naming it was open (2026-12-01, ar-646); a Forgejo landing
//!   that never searched GitHub closed ar-7188 on private #106 while public #4357 stayed open (ar-7279).
//! - `--owner` searches that owner in place of the PR's own, on Forgejo only: the private repo is the
//!   Forgejo user's, not the org the public repo moved to (2026-12-08, ar-8123).
//! - With no owner, a landing in either dotfiles repo also searches its pair's owner on the pair's
//!   forge: the public org and the private user are two names (2026-12-08, ar-8414: .dotfiles#5212 and
//!   #5221 closed merry-wondering-gizmo P4 and P6 while private #332 and #333 were open).
//! - The listed search covers the pair's GitHub owner too: it read only the PR's own, so a private
//!   landing's plan naming an open public PR never saw it (2026-12-08, ar-8465).
//! - An owner Forgejo has no user for has no PRs there, asked of the public user lookup without the
//!   token: a token without read:issue gets a 403 from the search for every owner, so a GitHub org with
//!   no Forgejo namesake could never land (ar-7359).
//! - A failed live read falls back to the PR store's last snapshot only under `--store-ok`, which the
//!   bash passes while the forgejo hold stands for the item (ar-9975, from ar-9726).

use super::plumb::{lastline, Forge};
use crate::json::{self, Value};
use agent_core::forge::api::{Client, Curl, Net};
use agent_core::forge::remote::Hosts;
use std::process::Command;

/// The most results one GitHub search returns: a list this long may be cut short, so it refuses.
pub const GH_SEARCH_MAX: usize = 1000; // mechanism: GitHub's search API cap

/// The landing the search runs for, as the bash entry holds it.
#[derive(Debug, Default, Clone)]
pub struct Ctx {
    /// The PR, `OWNER/REPO#N`.
    pub pr_ref: String,
    /// The PR's Forgejo repo, `HOST/OWNER/REPO`, empty on a GitHub landing.
    pub fj: String,
    /// The public and private dotfiles checkouts, whose origins name a dotfiles landing's pair.
    pub pub_dir: String,
    pub priv_dir: String,
    /// A failed live Forgejo read may read the PR store's snapshot instead.
    pub store_ok: bool,
}

impl Ctx {
    /// The PR's owner, `${pr_ref%%/*}`.
    fn owner(&self) -> &str {
        self.pr_ref.split('/').next().unwrap_or("")
    }

    /// Whether the PR is in a dotfiles repo, whose pair is held by another owner.
    fn dotfiles(&self) -> bool {
        let repo = self
            .pr_ref
            .rsplit_once('#')
            .map_or(&*self.pr_ref, |(r, _)| r);
        repo.contains('/') && (repo.ends_with("/.dotfiles") || repo.ends_with("/.dotfiles-private"))
    }
}

/// The effects a search has. [`Live`] is the real one; tests give a fake.
pub trait Tools {
    /// gh's stdout when it succeeds, else its stdout and stderr.
    fn gh(&mut self, args: &[String]) -> Result<String, String>;
    fn origin_owner(&mut self, dir: &str, forge: Forge) -> Option<String>;
    /// OWNER's open Forgejo PRs, read live, in the search shape; the line saying why not.
    fn fj_live(&mut self, owner: &str) -> Result<Vec<Value>, String>;
    /// `schedules-sync prs all --state open --stale-ok --by-repo`: exit code, stdout, stderr.
    fn store(&mut self) -> (i32, String, String);
}

/// The names in order, empty ones dropped, each once whatever its case.
fn unique(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        if !n.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&n)) {
            out.push(n);
        }
    }
    out
}

/// The owner of DIR's origin on `forge` when the PR is in a dotfiles repo, nothing otherwise.
fn pair_owner(t: &mut impl Tools, ctx: &Ctx, dir: &str, forge: Forge) -> String {
    if ctx.dotfiles() {
        t.origin_owner(dir, forge).unwrap_or_default()
    } else {
        String::new()
    }
}

/// The GitHub owners to search: the PR's own, then a dotfiles landing's pair; none when an owner is
/// given, since that search is Forgejo only. Both searches use it, so they never search different owners.
fn gh_owners(t: &mut impl Tools, ctx: &Ctx, owner: Option<&str>) -> Vec<String> {
    if owner.is_some() {
        return vec![];
    }
    let pair = pair_owner(t, ctx, &ctx.pub_dir, Forge::Gh);
    unique([ctx.owner().to_string(), pair])
}

/// GitHub's search of OWNER's open PRs. On a Forgejo landing an owner GitHub has no user for has no
/// GitHub PRs, so it lists none; an owner that exists but cannot be searched (a token without its
/// org), and any other failure, refuse.
fn gh_open(
    t: &mut impl Tools,
    ctx: &Ctx,
    owner: &str,
    args: &[&str],
) -> Result<Vec<Value>, String> {
    let mut call: Vec<String> = ["search", "prs", "--owner", owner, "--state", "open"]
        .map(String::from)
        .to_vec();
    call.extend(args.iter().map(|a| a.to_string()));
    let out = match t.gh(&call) {
        Ok(out) => out,
        Err(out) => {
            let absent = !ctx.fj.is_empty()
                && out.contains("cannot be searched either because the resources do not exist")
                && t.gh(&["api".to_string(), format!("users/{owner}")])
                    .is_err();
            return if absent { Ok(vec![]) } else { Err(out) };
        }
    };
    match json::parse(&out) {
        Some(Value::Arr(rows)) => Ok(rows),
        _ => Err(format!(
            "gh search prs --owner {owner}: not a PR list: {}",
            lastline(&out)
        )),
    }
}

/// OWNER's open Forgejo PRs: the live read, else under `--store-ok` the PR store's snapshot, saying
/// on stderr that it stood in. With no hold a failed read fails: a missing token or this machine's
/// network is a fault to fix, and the forge, up for everyone else, may hold a PR opened since.
fn fj_open(t: &mut impl Tools, ctx: &Ctx, owner: &str) -> Result<Vec<Value>, String> {
    match t.fj_live(owner) {
        Ok(rows) => Ok(rows),
        Err(why) if !ctx.store_ok => Err(why),
        Err(why) => {
            let (rc, out, err) = t.store();
            let (rows, notice) = store_rows(rc, &out, &err, owner, lastline(&why))?;
            eprintln!("agent-land: {notice}");
            Ok(rows)
        }
    }
}

/// OWNER's open PRs in each Forgejo repo the PR store syncs, from its snapshot (`schedules-sync prs
/// --stale-ok`, given as its exit, stdout and stderr), each body the store's first Item: line; with
/// the notice saying the store stood in for WHY (the failed live read) and how old it is. While
/// Forgejo is down nothing can open a PR on it, so the snapshot lags only by what changed since the
/// store's last good sync (every 10 minutes; --stale-ok refuses once none ran in 30). One of OWNER's
/// repos with no store file, or a store with no answer, fails with WHY first.
pub fn store_rows(
    rc: i32,
    out: &str,
    err: &str,
    owner: &str,
    why: &str,
) -> Result<(Vec<Value>, String), String> {
    let o = owner.to_lowercase();
    // stderr names a repo a line, "<host>/<owner>/<repo>: ...": one of OWNER's not read fails, one read stale is said.
    let mine = |line: &&str| {
        let n = line.split_whitespace().next().unwrap_or("").to_lowercase();
        let p: Vec<&str> = n.strip_suffix(':').unwrap_or(&n).split('/').collect();
        p.len() == 3 && p[1] == o
    };
    let stale = |line: &&str| line.ends_with("(--stale-ok)");
    let lines: Vec<&str> = err.lines().filter(mine).collect();
    let aged: Vec<&str> = lines.iter().copied().filter(stale).collect();
    let mut gone = lines
        .iter()
        .copied()
        .filter(|l| !stale(l))
        .collect::<Vec<_>>()
        .join("\n");
    // No answer is no snapshot, never an empty one.
    if rc > 1 || out.trim_end_matches('\n').is_empty() {
        if gone.is_empty() {
            gone = lastline(err.trim_end_matches('\n')).to_string();
        }
        if gone.is_empty() {
            gone = format!("schedules-sync prs exited {rc} with no answer");
        }
    }
    let refuse = |what: &str| format!("{why}; the PR store cannot stand in for it: {what}");
    if !gone.is_empty() {
        return Err(refuse(lastline(&gone)));
    }
    let Some(Value::Obj(repos)) = json::parse(out) else {
        return Err(refuse("schedules-sync prs: not a repo map"));
    };
    let rows = repos
        .iter()
        .flat_map(|(_, prs)| prs.items())
        .filter_map(|pr| store_row(pr, &o))
        .collect();
    let mut notice =
        format!("{why}; read {owner}'s open Forgejo PRs from the PR store's last snapshot instead");
    if !aged.is_empty() {
        notice.push_str(&format!(" ({})", aged.join("; ")));
    }
    Ok((rows, notice))
}

/// One store row in the search shape when it is an open Forgejo PR of owner `o` (lowercased).
fn store_row(pr: &Value, o: &str) -> Option<Value> {
    let repo = pr.at("repo").as_str().unwrap_or("");
    let parts: Vec<&str> = repo.split('/').collect();
    let owner = parts.get(1).copied().unwrap_or("");
    if pr.at("forge").as_str() != Some("forgejo") || owner.to_lowercase() != o {
        return None;
    }
    let item = pr
        .at("items")
        .items()
        .first()
        .and_then(Value::as_str)
        .unwrap_or("");
    let body = if item.is_empty() {
        String::new()
    } else {
        format!("Item: {item}")
    };
    Some(Value::obj(vec![
        ("number", pr.at("number").clone()),
        (
            "repository",
            Value::obj(vec![("nameWithOwner", Value::Str(parts[1..].join("/")))]),
        ),
        ("body", Value::Str(body)),
    ]))
}

/// Each row with `forge` set to FORGE.
fn tagged(rows: Vec<Value>, forge: &str) -> impl Iterator<Item = Value> + '_ {
    rows.into_iter().map(move |mut r| {
        r.put("forge", Value::Str(forge.to_string()));
        r
    })
}

/// The rows, each forge, number and repo (any case) once, first kept, in order.
fn dedupe(rows: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let repo = |r: &Value| {
        r.at("repository")
            .at("nameWithOwner")
            .as_str()
            .unwrap_or("")
            .to_lowercase()
    };
    let mut out: Vec<Value> = Vec::new();
    for r in rows {
        let seen = out.iter().any(|p| {
            p.at("forge") == r.at("forge")
                && p.at("number") == r.at("number")
                && repo(p) == repo(&r)
        });
        if !seen {
            out.push(r);
        }
    }
    out
}

/// The open PRs whose body may name ITEM: GitHub's body search of each [`gh_owners`] owner, and every
/// open Forgejo PR of the PR's owner (or `owner`) and, with no `owner`, the private pair's.
pub fn naming(
    t: &mut impl Tools,
    ctx: &Ctx,
    item: &str,
    owner: Option<&str>,
) -> Result<Vec<Value>, String> {
    let mut fj_owners = vec![owner.unwrap_or(ctx.owner()).to_string()];
    if owner.is_none() {
        fj_owners.push(pair_owner(t, ctx, &ctx.priv_dir, Forge::Fj));
    }
    let query = format!("Item: {item}");
    let mut gh = Vec::new();
    for o in gh_owners(t, ctx, owner) {
        let args = [
            "--match",
            "body",
            "--limit",
            "100",
            "--json",
            "number,repository,body",
            "--",
            &query,
        ];
        gh.extend(gh_open(t, ctx, &o, &args)?);
    }
    let mut fj = Vec::new();
    for o in unique(fj_owners) {
        fj.extend(fj_open(t, ctx, &o)?);
    }
    Ok(dedupe(tagged(gh, "gh").chain(tagged(fj, "fj"))))
}

/// Every open PR of each [`gh_owners`] owner on GitHub (one search per owner with no body query, since
/// the body search cannot list a PR with no Item: line), beside the Forgejo rows of HITS
/// ([`naming`]'s list, which already holds the pair's Forgejo owner). A list [`GH_SEARCH_MAX`] long may
/// be cut short, so it refuses.
pub fn listed(t: &mut impl Tools, ctx: &Ctx, hits: &str) -> Result<Vec<Value>, String> {
    let Some(Value::Arr(hits)) = json::parse(hits) else {
        return Err("open-prs-listed: stdin is not a PR list".to_string());
    };
    let max = GH_SEARCH_MAX.to_string();
    let mut gh = Vec::new();
    for o in gh_owners(t, ctx, None) {
        let got = gh_open(
            t,
            ctx,
            &o,
            &["--limit", &max, "--json", "number,repository,body"],
        )?;
        if got.len() == GH_SEARCH_MAX {
            return Err(format!(
                "GitHub lists {GH_SEARCH_MAX} or more open PRs for {o}, more than one search returns"
            ));
        }
        gh.extend(got);
    }
    let fj = hits
        .into_iter()
        .filter(|h| h.at("forge").as_str() == Some("fj"));
    Ok(dedupe(tagged(gh, "gh").chain(fj)))
}

/// Whether HOST's Forgejo says it has no user OWNER: its public user lookup, without the token,
/// answers 404 with Forgejo's own "does not exist" (a proxy's 404 is no answer). A private Forgejo org
/// reads 404 there too (assumed: none shares a GitHub owner's name). Any other answer, none included,
/// goes on to the search, which refuses loudly and never passes an empty list.
pub fn user_absent(net: &mut impl Net, host: &str, owner: &str) -> bool {
    let args = ["-s", "-w", "\n%{http_code}", "--max-time", "30"]
        .map(String::from)
        .into_iter()
        .chain([format!("https://{host}/api/v1/users/{owner}")])
        .collect::<Vec<_>>();
    let r = net.curl(&args, b"");
    if r.rc != 0 {
        return false;
    }
    let text = String::from_utf8_lossy(&r.body);
    let text = text.trim_end_matches('\n');
    let (body, code) = text.rsplit_once('\n').unwrap_or((text, text));
    let message = json::parse(body)
        .map(|v| v.at("message").text())
        .unwrap_or_default();
    code == "404" && (message.contains("does not exist") || message.contains("Does not exist"))
}

/// Every open PR of OWNER on HOST's Forgejo, in the search shape, a page at a time.
pub fn live_rows<N: Net>(
    client: &mut Client<N>,
    host: &str,
    owner: &str,
) -> Result<Vec<Value>, String> {
    let fail = |why: &str| format!("Forgejo issues/search on {host}: {why}");
    let path = format!("search?type=pulls&state=open&owner={owner}");
    let prs = client
        .pages(&format!("{host}/issues"), &path, None)
        .map_err(|f| fail(lastline(&f.err)))?;
    prs.iter()
        .map(|pr| match json::parse(&pr.to_string()) {
            Some(pr @ Value::Obj(_)) => Ok(Value::obj(vec![
                ("number", pr.at("number").clone()),
                (
                    "repository",
                    Value::obj(vec![(
                        "nameWithOwner",
                        pr.at("repository").at("full_name").clone(),
                    )]),
                ),
                ("body", pr.at("body").clone()),
            ])),
            _ => Err(fail("not a PR list")),
        })
        .collect()
}

/// The real effects: gh, the checkouts' origins, Forgejo through agent-core and the PR store.
pub struct Live {
    fj: String,
    /// The token the caller held, then the one the first read fetched, for every later owner.
    have: String,
}

impl Live {
    pub fn new(fj: &str, have: String) -> Live {
        Live {
            fj: fj.to_string(),
            have,
        }
    }
}

impl Tools for Live {
    /// Run from /: the searches name their owner and need no checkout, and a checkout reaped under the
    /// landing leaves no cwd (ar-9819).
    fn gh(&mut self, args: &[String]) -> Result<String, String> {
        match crate::output(Command::new("gh").args(args).current_dir("/")) {
            Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
            Ok(o) => Err(format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            )
            .trim_end_matches('\n')
            .to_string()),
            Err(e) => Err(format!("gh: {e}")),
        }
    }

    fn origin_owner(&mut self, dir: &str, forge: Forge) -> Option<String> {
        super::plumb::origin_owner(dir, forge)
    }

    /// One host: the listed hosts are one instance under its LAN and public names, and a Forgejo
    /// landing asks the host it already holds a token for.
    fn fj_live(&mut self, owner: &str) -> Result<Vec<Value>, String> {
        let hosts = Hosts::from_env();
        let host = match self.fj.split('/').next().filter(|h| !h.is_empty()) {
            Some(h) => h.to_string(),
            None => match hosts.0.split_whitespace().next() {
                Some(h) => h.to_string(),
                None => return Ok(vec![]),
            },
        };
        if self.fj.is_empty() && user_absent(&mut Curl::from_env(), &host, owner) {
            return Ok(vec![]);
        }
        let mut client = crate::forge::client_for(&format!("{host}/{owner}"), &self.have)
            .map_err(|f| format!("Forgejo: {}", f.err.trim_end_matches('\n')))?;
        self.have = client.token.clone();
        live_rows(&mut client, &host, owner)
    }

    fn store(&mut self) -> (i32, String, String) {
        let prog = std::env::var("SCHEDULES_SYNC")
            .ok()
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "schedules-sync".to_string());
        let args = ["prs", "all", "--state", "open", "--stale-ok", "--by-repo"];
        match crate::output(Command::new(&prog).args(args)) {
            Ok(o) => (
                o.status.code().unwrap_or(1),
                String::from_utf8_lossy(&o.stdout).into_owned(),
                String::from_utf8_lossy(&o.stderr).into_owned(),
            ),
            Err(e) => (127, String::new(), format!("{prog}: {e}\n")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::forge::api::Reply;
    use std::collections::VecDeque;
    use std::time::Duration;

    /// Answers by the call: gh by its first argument after `search prs --owner`, or `api`.
    #[derive(Default)]
    struct Fake {
        gh: Vec<(String, Result<String, String>)>,
        gh_api_ok: bool,
        pub_owner: Option<String>,
        priv_owner: Option<String>,
        fj: Vec<(String, Result<Vec<Value>, String>)>,
        store: (i32, String, String),
        calls: Vec<String>,
    }

    impl Tools for Fake {
        fn gh(&mut self, args: &[String]) -> Result<String, String> {
            self.calls.push(format!("gh {}", args.join(" ")));
            if args[0] == "api" {
                return if self.gh_api_ok {
                    Ok("{}".into())
                } else {
                    Err("404".into())
                };
            }
            let owner = &args[3];
            self.gh
                .iter()
                .find(|(o, _)| o == owner)
                .map_or(Ok("[]".into()), |(_, r)| r.clone())
        }
        fn origin_owner(&mut self, dir: &str, _forge: Forge) -> Option<String> {
            match dir {
                "/pub" => self.pub_owner.clone(),
                "/priv" => self.priv_owner.clone(),
                _ => None,
            }
        }
        fn fj_live(&mut self, owner: &str) -> Result<Vec<Value>, String> {
            self.calls.push(format!("fj {owner}"));
            self.fj
                .iter()
                .find(|(o, _)| o == owner)
                .map_or(Ok(vec![]), |(_, r)| r.clone())
        }
        fn store(&mut self) -> (i32, String, String) {
            self.calls.push("store".into());
            self.store.clone()
        }
    }

    fn ctx(pr_ref: &str, fj: &str) -> Ctx {
        Ctx {
            pr_ref: pr_ref.into(),
            fj: fj.into(),
            pub_dir: "/pub".into(),
            priv_dir: "/priv".into(),
            store_ok: false,
        }
    }

    fn rows(text: &str) -> Vec<Value> {
        json::parse(text).unwrap().items().to_vec()
    }

    fn compact(v: Vec<Value>) -> String {
        Value::Arr(v).to_json()
    }

    #[test]
    fn a_dotfiles_landing_searches_its_pair_on_each_forge_and_dedupes() {
        let mut t = Fake {
            pub_owner: Some("Org".into()),
            priv_owner: Some("me".into()),
            gh: vec![(
                "org".into(),
                Ok(r#"[{"number":5,"repository":{"nameWithOwner":"org/.dotfiles"},"body":"Item: ship"},{"number":5,"repository":{"nameWithOwner":"ORG/.dotfiles"},"body":"x"}]"#.into()),
            )],
            fj: vec![("me".into(), Ok(rows(r#"[{"number":5,"repository":{"nameWithOwner":"me/p"},"body":"b"}]"#)))],
            ..Fake::default()
        };
        let got = naming(&mut t, &ctx("org/.dotfiles#42", ""), "ship", None).unwrap();
        assert_eq!(
            compact(got),
            r#"[{"number":5,"repository":{"nameWithOwner":"org/.dotfiles"},"body":"Item: ship","forge":"gh"},{"number":5,"repository":{"nameWithOwner":"me/p"},"body":"b","forge":"fj"}]"#
        );
        // Org is the PR's own owner in another case: searched once; the fj owners are org and me.
        assert_eq!(
            t.calls,
            [
                "gh search prs --owner org --state open --match body --limit 100 --json number,repository,body -- Item: ship",
                "fj org",
                "fj me"
            ]
        );
    }

    #[test]
    fn an_owner_searches_forgejo_only_and_another_repo_has_no_pair() {
        let mut t = Fake {
            pub_owner: Some("org".into()),
            priv_owner: Some("me".into()),
            ..Fake::default()
        };
        naming(&mut t, &ctx("o/r#1", ""), "ship", Some("me")).unwrap();
        assert_eq!(t.calls, ["fj me"]);
        t.calls.clear();
        naming(&mut t, &ctx("o/r#1", ""), "ship", None).unwrap();
        assert_eq!(t.calls.len(), 2);
        assert_eq!(t.calls[1], "fj o");
    }

    #[test]
    fn an_owner_github_cannot_search_lists_none_only_on_a_forgejo_landing_with_no_such_user() {
        let gone = "cannot be searched either because the resources do not exist";
        let mut t = Fake {
            gh: vec![("me".into(), Err(gone.into()))],
            ..Fake::default()
        };
        assert_eq!(
            naming(&mut t, &ctx("me/p#1", "fj.example/me/p"), "x", None),
            Ok(vec![])
        );
        assert_eq!(
            naming(&mut t, &ctx("me/p#1", ""), "x", None),
            Err(gone.into())
        );
        t.gh_api_ok = true;
        assert_eq!(
            naming(&mut t, &ctx("me/p#1", "fj.example/me/p"), "x", None),
            Err(gone.into())
        );
        let mut t = Fake {
            gh: vec![(
                "me".into(),
                Err("gh: API rate limit exceeded (HTTP 403)".into()),
            )],
            ..Fake::default()
        };
        assert!(naming(&mut t, &ctx("me/p#1", "fj.example/me/p"), "x", None).is_err());
    }

    #[test]
    fn a_failed_forgejo_read_reads_the_store_only_when_allowed() {
        let store = r#"{"fj.example/me/.dotfiles-private":[{"forge":"forgejo","repo":"fj.example/me/.dotfiles-private","number":332,"items":["ship"]},{"forge":"forgejo","repo":"fj.example/other/x","number":1}],"org/.dotfiles":[{"forge":"github","repo":"org/.dotfiles","number":42}]}"#;
        let mut t = Fake {
            fj: vec![(
                "me".into(),
                Err("curl\nForgejo issues/search on fj.example: down".into()),
            )],
            store: (0, store.into(), String::new()),
            ..Fake::default()
        };
        let mut c = ctx("me/.dotfiles-private#1", "fj.example/me/.dotfiles-private");
        assert_eq!(
            naming(&mut t, &c, "ship", Some("me")),
            Err("curl\nForgejo issues/search on fj.example: down".into())
        );
        assert!(!t.calls.contains(&"store".to_string()));
        c.store_ok = true;
        assert_eq!(
            compact(naming(&mut t, &c, "ship", Some("me")).unwrap()),
            r#"[{"number":332,"repository":{"nameWithOwner":"me/.dotfiles-private"},"body":"Item: ship","forge":"fj"}]"#
        );
    }

    #[test]
    fn the_store_refuses_a_gone_repo_or_no_answer_and_says_an_aged_one() {
        let why = "Forgejo issues/search on fj.example: down";
        let refuse = |what: &str| {
            Err(format!(
                "{why}; the PR store cannot stand in for it: {what}"
            ))
        };
        assert_eq!(
            store_rows(0, "", "", "me", why),
            refuse("schedules-sync prs exited 0 with no answer")
        );
        assert_eq!(store_rows(2, "{}", "boom\n\n", "me", why), refuse("boom"));
        let gone = "fj.example/Me/p: no PR store at /x\nfj.example/other/q: no PR store at /y\n";
        assert_eq!(
            store_rows(1, "{}", gone, "me", why),
            refuse("fj.example/Me/p: no PR store at /x")
        );
        assert_eq!(
            store_rows(0, "[]", "", "me", why),
            refuse("schedules-sync prs: not a repo map")
        );
        let aged = "fj.example/me/p: PRs last synced 2h ago, read as last synced (--stale-ok)\n";
        let (got, notice) = store_rows(0, "{}", aged, "ME", why).unwrap();
        assert!(got.is_empty());
        assert_eq!(
            notice,
            format!("{why}; read ME's open Forgejo PRs from the PR store's last snapshot instead (fj.example/me/p: PRs last synced 2h ago, read as last synced (--stale-ok))")
        );
    }

    #[test]
    fn listed_adds_every_open_github_pr_to_the_forgejo_hits_and_refuses_a_full_page() {
        let hits = r#"[{"number":1,"repository":{"nameWithOwner":"o/r"},"forge":"gh"},{"number":2,"repository":{"nameWithOwner":"me/p"},"forge":"fj"}]"#;
        let mut t = Fake {
            gh: vec![(
                "o".into(),
                Ok(r#"[{"number":3,"repository":{"nameWithOwner":"o/r"},"body":""}]"#.into()),
            )],
            ..Fake::default()
        };
        assert_eq!(
            compact(listed(&mut t, &ctx("o/r#1", ""), hits).unwrap()),
            r#"[{"number":3,"repository":{"nameWithOwner":"o/r"},"body":"","forge":"gh"},{"number":2,"repository":{"nameWithOwner":"me/p"},"forge":"fj"}]"#
        );
        assert_eq!(
            t.calls,
            ["gh search prs --owner o --state open --limit 1000 --json number,repository,body"]
        );
        let full = Value::Arr(vec![Value::obj(vec![]); GH_SEARCH_MAX]).to_json();
        let mut t = Fake {
            gh: vec![("o".into(), Ok(full))],
            ..Fake::default()
        };
        assert_eq!(
            listed(&mut t, &ctx("o/r#1", ""), "[]"),
            Err("GitHub lists 1000 or more open PRs for o, more than one search returns".into())
        );
        assert!(listed(&mut t, &ctx("o/r#1", ""), "junk").is_err());
    }

    /// curl replies in order; the args of each call.
    struct Net1(VecDeque<Reply>, Vec<Vec<String>>);

    impl Net for Net1 {
        fn curl(&mut self, args: &[String], _stdin: &[u8]) -> Reply {
            self.1.push(args.to_vec());
            self.0.pop_front().expect("an unexpected curl call")
        }
        fn sleep(&mut self, _d: Duration) {}
    }

    fn reply(rc: i32, body: &str, err: &str) -> Reply {
        Reply {
            rc,
            body: body.as_bytes().to_vec(),
            err: err.as_bytes().to_vec(),
        }
    }

    #[test]
    fn only_forgejos_own_404_says_the_user_is_absent() {
        let absent =
            |r: Reply| user_absent(&mut Net1(VecDeque::from([r]), vec![]), "fj.example", "o");
        assert!(absent(reply(
            0,
            "{\"message\":\"user redirect does not exist [name: o]\"}\n404",
            ""
        )));
        assert!(!absent(reply(0, "404 page not found\n404", "")));
        assert!(!absent(reply(0, "{\"message\":\"Forbidden\"}\n403", "")));
        assert!(!absent(reply(7, "", "curl: (7) Failed to connect")));
        assert!(!absent(reply(0, "{\"login\":\"o\"}\n200", "")));
    }

    fn client(replies: Vec<Reply>) -> Client<Net1> {
        Client {
            net: Net1(replies.into(), vec![]),
            token: "tok".into(),
            gate_wait: Duration::ZERO,
            gate_tries: 1,
        }
    }

    #[test]
    fn the_live_read_pages_on_and_names_the_host_in_a_failure() {
        let full = format!(
            "[{}]",
            vec![r#"{"number":1,"repository":{"full_name":"o/p"},"body":"Item: x"}"#; 50].join(",")
        );
        let mut c = client(vec![
            reply(0, &full, ""),
            reply(
                0,
                r#"[{"number":2,"repository":{"full_name":"o/q"},"body":null}]"#,
                "",
            ),
        ]);
        let got = live_rows(&mut c, "fj.example", "o").unwrap();
        assert_eq!(got.len(), 51);
        assert_eq!(
            got[50].to_json(),
            r#"{"number":2,"repository":{"nameWithOwner":"o/q"},"body":null}"#
        );
        let urls: Vec<&String> = c.net.1.iter().map(|a| a.last().unwrap()).collect();
        assert_eq!(urls[1], "https://fj.example/api/v1/repos/issues/search?type=pulls&state=open&owner=o&limit=50&page=2");
        let mut c = client(vec![
            reply(0, &full, ""),
            reply(28, "", "curl: (28) Operation timed out\n"),
        ]);
        assert_eq!(
            live_rows(&mut c, "fj.example", "o"),
            Err("Forgejo issues/search on fj.example: curl: (28) Operation timed out".into())
        );
        let mut c = client(vec![reply(0, "[1]", "")]);
        assert_eq!(
            live_rows(&mut c, "fj.example", "o"),
            Err("Forgejo issues/search on fj.example: not a PR list".into())
        );
    }
}
