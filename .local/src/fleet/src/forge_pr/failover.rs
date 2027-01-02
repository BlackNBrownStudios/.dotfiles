//! `failover on|off|status [<checkout or project>]`: move a Forgejo-canonical repo's landing to its
//! GitHub mirror while Forgejo is down, and back afterward without losing a merge (home-config
//! docs/gitops.md "Failover").
//!
//! - `on`: GitHub becomes the landing forge: set the GitHub repo variable FORGE_FAILOVER=1 (the
//!   mirror's reject-pull-requests workflow then leaves PRs open), then write the state file.
//! - `off`: fast-forward Forgejo's default branch to GitHub's, then clear both. Refuses, state kept,
//!   when Forgejo holds a commit GitHub lacks.
//! - `status`: on or off, since when.
//!
//! The repo must commit the mirror marker (agent-core remote::marked). State: one file per repo
//! under the forge state dir (remote::failover_file), the only thing the forge checks read. Nothing
//! here forces a push: a diverged branch stops the run. FORGE_GH is the gh binary (a test seam).

use super::{failed, said, Sys};
use crate::ask::sys::Ran;
use agent_core::forge::remote;
use fleet_base::json::Value;
use std::path::Path;

/// One failover verb on the repo AT (a checkout, else a project the map's `paths` name).
pub(super) fn failover(sys: &Sys, how: &str, at: &str) -> Ran {
    if !matches!(how, "on" | "off" | "status") {
        return super::usage();
    }
    match Repo::find(sys, at).and_then(|r| r.verb(sys, how, at)) {
        Ok(said) => said,
        Err(why) => failed(1, &format!("forge-failover: {why}")),
    }
}

/// A Forgejo-canonical checkout and its two remotes.
struct Repo {
    top: String,
    github: String,
    forgejo: String,
    slug: String,
    state: std::path::PathBuf,
}

/// AT itself when it is a directory, else the checkout the project map's `paths` names for project AT.
fn checkout_of(sys: &Sys, at: &str) -> Result<String, String> {
    if Path::new(at).is_dir() {
        return Ok(at.to_string());
    }
    let map = sys.project_map();
    let paths = map.at("paths").entries();
    let key = paths
        .iter()
        .find(|(_, v)| v.as_str() == Some(at))
        .map(|(k, _)| k);
    let home = fleet_base::var("HOME");
    let dir = key
        .map(|k| {
            k.strip_prefix('~')
                .map_or(k.clone(), |rest| format!("{home}{rest}"))
        })
        .unwrap_or_default();
    if dir.is_empty() || !Path::new(&dir).is_dir() {
        let map = sys.map.display();
        return Err(format!(
            "{at} is neither a directory nor a project in {map}"
        ));
    }
    Ok(dir)
}

impl Repo {
    fn find(sys: &Sys, at: &str) -> Result<Repo, String> {
        let dir = checkout_of(sys, at)?;
        let top = sys
            .git_out(&dir, &["rev-parse", "--show-toplevel"])
            .ok_or_else(|| format!("{dir} is not a git checkout"))?;
        if !remote::marked(&top) {
            return Err(format!("{top} does not commit .forgejo/workflows/mirror-to-github.yaml: it is not Forgejo-canonical, so there is nothing to fail over"));
        }
        // The URL as configured, not as url.<base>.insteadOf rewrites it (the drill maps both to local paths).
        let url = |name: &str| {
            sys.git_out(
                &top,
                &["config", "--get", &format!("remote.{name}.pushurl")],
            )
            .or_else(|| sys.git_out(&top, &["config", "--get", &format!("remote.{name}.url")]))
            .unwrap_or_default()
        };
        let (mut github, mut forgejo) = (String::new(), String::new());
        for name in sys
            .git_out(&top, &["remote"])
            .unwrap_or_default()
            .split_whitespace()
        {
            let host = remote::url_host(&url(name));
            let on_github =
                host == "github.com" || host == "ssh.github.com" || host.starts_with("github.com-");
            let pick = if on_github { &mut github } else { &mut forgejo };
            if pick.is_empty() {
                *pick = name.to_string();
            }
        }
        if github.is_empty() {
            return Err(format!("{top} has no remote on github.com"));
        }
        if forgejo.is_empty() {
            return Err(format!("{top} has no Forgejo remote"));
        }
        Ok(Repo {
            slug: remote::url_repo(&url(&github)),
            state: remote::failover_file(&top, &remote::state_dir()),
            top,
            github,
            forgejo,
        })
    }

    fn gh(&self, sys: &Sys, args: &[&str]) -> bool {
        let gh = fleet_base::var_or("FORGE_GH", "gh");
        let mut w = vec![gh.as_str()];
        w.extend_from_slice(args);
        w.extend(["--repo", &self.slug]);
        sys.run(&w).ok()
    }

    fn verb(&self, sys: &Sys, how: &str, at: &str) -> Result<Ran, String> {
        let slug = &self.slug;
        let line = |s: String| Ok(said(0, format!("{s}\n")));
        match how {
            "status" => match std::fs::read_to_string(&self.state) {
                Ok(text) => {
                    let since =
                        fleet_base::json::parse(&text).map(|v| v.str_at("since").to_string());
                    let since = since
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "unknown".into());
                    line(format!("on since {since}: {slug} lands on GitHub"))
                }
                Err(_) => line(format!("off: {slug} lands on Forgejo")),
            },
            "on" => {
                if self.state.exists() {
                    return line(format!("already on ({})", self.state.display()));
                }
                // The variable first: if GitHub refuses it, nothing has switched, and the failure is the answer.
                if !self.gh(sys, &["variable", "set", "FORGE_FAILOVER", "--body", "1"]) {
                    return Err(format!("could not set FORGE_FAILOVER on {slug}: GitHub is not usable, so landing there would stall"));
                }
                let now = fleet_base::clock::now_f64() as i64;
                let state = Value::obj(vec![
                    ("since", Value::Str(fleet_base::clock::utc_z(now))),
                    ("github", Value::Str(slug.clone())),
                    ("github_remote", Value::Str(self.github.clone())),
                    ("forgejo_remote", Value::Str(self.forgejo.clone())),
                ]);
                if let Some(d) = self.state.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                std::fs::write(&self.state, format!("{}\n", state.to_json()))
                    .map_err(|e| format!("could not write {}: {e}", self.state.display()))?;
                line(format!("on: {slug} now lands on GitHub (remote {}). When Forgejo is back: agent-core forge failover off {at}", self.github))
            }
            _ => self.off(sys),
        }
    }

    /// The tip of BRANCH on REMOTE, empty when it has none; None when the remote cannot be read.
    fn tip(&self, sys: &Sys, remote: &str, branch: &str) -> Option<String> {
        let out = sys.git_out(
            &self.top,
            &["ls-remote", remote, &format!("refs/heads/{branch}")],
        )?;
        Some(out.split('\t').next().unwrap_or("").to_string())
    }

    fn off(&self, sys: &Sys) -> Result<Ran, String> {
        if !self.state.exists() {
            return Ok(said(0, "already off\n".into()));
        }
        let (top, gh, fj, slug) = (&self.top, &self.github, &self.forgejo, &self.slug);
        let head = sys
            .git_out(top, &["ls-remote", "--symref", gh, "HEAD"])
            .unwrap_or_default();
        let branch = head
            .lines()
            .find_map(|l| {
                let rest = l.strip_prefix("ref: refs/heads/")?;
                let (b, tail) = rest.split_once(char::is_whitespace)?;
                (tail.trim() == "HEAD").then(|| b.to_string())
            })
            .ok_or_else(|| format!("could not read {gh}'s default branch; failover stays on"))?;
        if !sys.git(top, &["fetch", "-q", gh, &branch]).ok() {
            return Err(format!("fetch from {gh} failed; failover stays on"));
        }
        let gh_tip = sys
            .git_out(top, &["rev-parse", "FETCH_HEAD"])
            .unwrap_or_default();
        let fj_tip = self
            .tip(sys, fj, &branch)
            .ok_or_else(|| format!("Forgejo ({fj}) is unreachable; failover stays on"))?;
        if !fj_tip.is_empty() && fj_tip != gh_tip {
            if !sys.git(top, &["fetch", "-q", fj, &branch]).ok() {
                return Err(format!("fetch from {fj} failed; failover stays on"));
            }
            if !sys
                .git(top, &["merge-base", "--is-ancestor", &fj_tip, &gh_tip])
                .ok()
            {
                return Err(format!("{fj}/{branch} ({fj_tip}) holds commits {gh}/{branch} ({gh_tip}) lacks: they diverged. Merge them by hand into one branch, push it to both, then run this again. Failover stays on."));
            }
        }
        let spec = format!("{gh_tip}:refs/heads/{branch}");
        if !sys.git(top, &["push", "-q", fj, &spec]).ok() {
            return Err(format!("push to {fj} was refused; failover stays on"));
        }
        if self.tip(sys, fj, &branch).as_deref() != Some(gh_tip.as_str()) {
            return Err(format!(
                "{fj}/{branch} is not at {gh_tip} after the push; failover stays on"
            ));
        }
        if !self.gh(sys, &["variable", "delete", "FORGE_FAILOVER"]) {
            return Err(format!("Forgejo is caught up, but deleting FORGE_FAILOVER on {slug} failed; failover stays on, run this again"));
        }
        let _ = std::fs::remove_file(&self.state);
        Ok(said(
            0,
            format!(
                "off: {fj}/{branch} fast-forwarded to {gh_tip}; {slug} lands on Forgejo again\n"
            ),
        ))
    }
}
