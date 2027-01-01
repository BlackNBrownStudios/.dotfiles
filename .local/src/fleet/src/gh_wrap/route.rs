//! Which repo a gh call names, and whether the GitHub App can answer it: the owner whose installation token a read uses.

use std::process::Stdio;

use fleet_base::ere::Ere;

/// `gh api` paths the App holds no permission for (self-hosted runners need Administration), so they go
/// on the user's token at once. Routed, every one was refused (user:app-denied), and while the App backed
/// off it waited and exited 75 for a budget it never spends: mac-mini's runner read in the ansible play
/// sat 29 minutes and failed the run (hc-2568, 2026-12-31).
pub(super) const APP_UNREADABLE: &[&str] = &["actions/runners"];

/// The owner of `[host/]owner/repo` or its URL, when the host is github.com.
fn owner_of(r: &str) -> Option<String> {
    let r = r.strip_prefix("https://").unwrap_or(r);
    let r = r.strip_prefix("http://").unwrap_or(r);
    let r = r.strip_prefix("github.com/").unwrap_or(r);
    match r.split_once('/') {
        Some((o, rest)) if !rest.contains('/') => Some(o.to_string()),
        _ => None,
    }
}

/// The owner of this directory's origin, when it is the only GitHub remote and no `gh repo
/// set-default` names another: gh would pick a different repo otherwise.
fn origin_owner() -> Option<String> {
    let (rc, cfg) = fleet_base::code_and_out(
        agent_core::forge::remote::git_cmd(
            "",
            &["config", "--get-regexp", r"^remote\..*\.(url|gh-resolved)$"],
        )
        .stderr(Stdio::null()),
    );
    if rc != 0 {
        return None;
    }
    let lines: Vec<&str> = cfg.lines().collect();
    if lines.iter().filter(|l| l.contains("github.com")).count() != 1 || cfg.contains("gh-resolved")
    {
        return None;
    }
    let url = lines.iter().find_map(|l| {
        let mut w = l.split_whitespace();
        (w.next() == Some("remote.origin.url")).then(|| w.next().unwrap_or("").to_string())
    })?;
    let o = Ere::new(r"github\.com[:/]([^/]+)/").group(&url, 1);
    (!o.is_empty()).then_some(o)
}

/// Whether the call is a kind an App token can answer: a read on github.com, no `@me`, no `--watch`.
fn app_kind(args: &[String]) -> bool {
    if fleet_base::var_or("GH_HOST", "github.com") != "github.com" {
        return false;
    }
    let mut json = false;
    for a in args {
        // --watch: a watch can outlive the token's hour and die with a 401 partway through.
        if a.contains("@me") || a == "--watch" {
            return false;
        }
        json |= a == "--json" || a.starts_with("--json=");
    }
    match (crate::nth(args, 0), crate::nth(args, 1)) {
        ("run", "list" | "view" | "download")
        | ("pr", "checks" | "diff")
        | ("workflow", "list" | "view")
        | ("release", "list" | "view" | "download")
        | ("api", _) => true,
        // the text view reads project fields an App may not see
        ("pr" | "issue", "list" | "view") => json,
        _ => false,
    }
}

/// What the call's flags name: its repo, an api call's path and method, and whether it sends fields.
#[derive(Default)]
struct Named {
    repo: String,
    path: String,
    method: String,
    fields: bool,
}

/// One joined flag (`--repo=x`, `-Rx`, `-Xx`, `-fx`) or positional `a` into `n`; false for a host not github.com.
fn name_one(n: &mut Named, a: &str) -> bool {
    if let Some(v) = a.strip_prefix("--repo=") {
        n.repo = v.into();
    } else if let Some(v) = a.strip_prefix("-R").filter(|v| !v.is_empty()) {
        n.repo = v.into();
    } else if let Some(v) = a.strip_prefix("--method=") {
        n.method = v.into();
    } else if let Some(v) = a.strip_prefix("-X").filter(|v| !v.is_empty()) {
        n.method = v.into();
    } else if ["-f", "-F"].iter().any(|p| a.len() > 2 && a.starts_with(p))
        || ["--field=", "--raw-field=", "--input="]
            .iter()
            .any(|p| a.starts_with(p))
    {
        n.fields = true;
    } else if let Some(v) = a.strip_prefix("--hostname=") {
        return v == "github.com";
    } else if a.starts_with('-') {
    } else if let Some(u) = a
        .strip_prefix("https://github.com/")
        .filter(|u| u.contains('/'))
    {
        // a PR or run URL names its repo
        n.repo = format!("{}/x", u.split('/').next().unwrap_or(""));
    } else if n.path.is_empty() {
        n.path = a.into();
    }
    true
}

/// The call's flags after its verb, read as gh reads them; None for a host not github.com.
fn named(args: &[String], skip: usize) -> Option<Named> {
    let mut n = Named {
        repo: fleet_base::var("GH_REPO"),
        ..Named::default()
    };
    let mut rest = args.iter().skip(skip);
    while let Some(a) = rest.next() {
        let mut next = || rest.next().cloned().unwrap_or_default();
        match a.as_str() {
            "-R" | "--repo" => n.repo = next(),
            "-X" | "--method" => n.method = next(),
            "-f" | "-F" | "--field" | "--raw-field" | "--input" => {
                n.fields = true;
                next();
            }
            "--hostname" => {
                if next() != "github.com" {
                    return None;
                }
            }
            "-H" | "--header" | "-q" | "--jq" | "-t" | "--template" | "-p" | "--preview"
            | "--cache" => {
                next();
            }
            _ => {
                if !name_one(&mut n, a) {
                    return None;
                }
            }
        }
    }
    Some(n)
}

/// An api call's repo: Some("") for a GET on `repos/{owner}/`, which gh fills, the path's own, or None for a
/// write or a path outside `repos/`.
fn api_repo(n: &Named) -> Option<String> {
    let method = match n.method.as_str() {
        "" if n.fields => "POST",
        "" => "GET",
        m => m,
    };
    if method.to_uppercase() != "GET" {
        return None;
    }
    let path = n.path.strip_prefix('/').unwrap_or(&n.path);
    let bare = path.split('?').next().unwrap_or("");
    if APP_UNREADABLE
        .iter()
        .any(|u| bare.ends_with(u) || bare.contains(&format!("{u}/")))
    {
        return None;
    }
    if path.starts_with("repos/{owner}/") || path.starts_with("repos/:owner/") {
        // gh fills these from GH_REPO, else the directory
        Some(n.repo.clone())
    } else {
        let r = path.strip_prefix("repos/").filter(|r| r.contains('/'))?;
        Some(format!("{}/x", r.split('/').next().unwrap_or("")))
    }
}

/// The repo a github.com call names, as [`api_repo`] reads an api call's; Some("") when it names none.
pub(super) fn named_repo(args: &[String]) -> Option<String> {
    let api = crate::nth(args, 0) == "api";
    let n = named(args, if api { 1 } else { 2 })?;
    if api {
        api_repo(&n)
    } else {
        Some(n.repo)
    }
}

/// The owner whose installation token this read-only call can use.
pub(super) fn route_owner(args: &[String]) -> Option<String> {
    if !app_kind(args) {
        return None;
    }
    let repo = named_repo(args)?;
    if repo.is_empty() {
        origin_owner()
    } else {
        owner_of(&repo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn owners() {
        assert_eq!(owner_of("acme/x").as_deref(), Some("acme"));
        assert_eq!(
            owner_of("https://github.com/acme/x").as_deref(),
            Some("acme")
        );
        assert_eq!(owner_of("host/acme/x"), None);
        assert_eq!(
            route_owner(&v("run view 5 -R acme/x")).as_deref(),
            Some("acme")
        );
        assert_eq!(route_owner(&v("pr view 5 -R acme/x")), None);
        assert_eq!(
            route_owner(&v("api repos/acme/x/runs")).as_deref(),
            Some("acme")
        );
        assert_eq!(route_owner(&v("api repos/acme/x/runs -f a=b")), None);
        assert_eq!(
            route_owner(&v("api repos/acme/x/actions/runners?name=mac-mini-mac")),
            None
        );
        assert_eq!(
            route_owner(&v("api repos/acme/x/actions/runners/7/labels")),
            None
        );
        assert_eq!(
            route_owner(&v("api repos/acme/x/actions/runs")).as_deref(),
            Some("acme")
        );
        assert_eq!(
            route_owner(&v("pr checks https://github.com/acme/x/pull/5")).as_deref(),
            Some("acme")
        );
    }
}
