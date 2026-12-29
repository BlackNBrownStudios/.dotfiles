//! The grant the forge bot holds on each checkout's Forgejo repo. A fleet worker pushes and merges
//! as that bot (DISPATCH_FORGE_BOT), so an item in a repo that grants it less than write starts only
//! on the tools lease holder, whose forge token is the human's (lease.rs).
//!
//! Its `fleet-dispatch store` op (pace.sh):
//! bot-grants   read the grant on every checkout the project map lists, keep them as DISPATCH_GRANT_CACHE, and log the repos whose grant is unread

use super::op::Ops;
use super::sys;
use crate::forge::client_for;
use crate::json::{self, Value};
use agent_core::forge::remote::{self, Hosts, NotForgejo};
use std::path::PathBuf;

/// One checkout's read: `repo` with its permission (none, read, write, admin or owner), or neither
/// for a repo that lands on GitHub or that no forge names; `why` when the forge did not say.
#[derive(Clone, Debug, Default, PartialEq)]
struct Grant {
    dir: String,
    held: Option<(String, String)>,
    why: String,
}

impl Grant {
    fn line(&self) -> String {
        let held = self
            .held
            .as_ref()
            .map(|(repo, perm)| format!("{repo} {perm}"));
        format!("{}|{}|{}", self.dir, held.unwrap_or_default(), self.why)
    }
}

/// What one ask of the forge came to.
enum Asked {
    /// The answer's body, or an error's.
    Body(bool, String),
    /// No token may go to that host; other hosts may still answer.
    Unlisted(String),
    /// No token at all.
    NoToken(String),
}

/// The grants on `dirs`. One try a repo: once the forge did not answer or no token was found, the
/// later dirs are skipped, so a forge that is down costs a probe one timeout. An unread grant holds
/// no item: it is one more failed push, as it was before this check.
fn grants(
    dirs: &[String],
    repo_of: impl Fn(&str) -> Option<String>,
    mut ask: impl FnMut(&str) -> Asked,
    secs: &str,
) -> Vec<Grant> {
    let mut down = String::new();
    let mut read = |dir: &String| {
        let mut g = Grant {
            dir: dir.clone(),
            ..Grant::default()
        };
        let Some(repo) = repo_of(dir) else { return g };
        if !down.is_empty() {
            g.why = format!("{repo}: skipped, {down}");
            return g;
        }
        match ask(&repo) {
            Asked::Unlisted(e) => g.why = format!("{repo}: {e}"),
            Asked::NoToken(e) => {
                g.why = format!("{repo}: {e}");
                down.clone_from(&g.why);
            }
            Asked::Body(ok, body) => {
                let doc = json::parse(body.trim()).unwrap_or(Value::Null);
                match (ok, doc.str_at("permission")) {
                    (true, "") => g.why = format!("{repo}: no permission in the forge's answer"),
                    (true, perm) => g.held = Some((repo, perm.to_string())),
                    (false, _) if doc.at("message").truthy() => {
                        let said = doc.at("message").text().replace(['|', '\n'], " ");
                        g.why = format!("{repo}: the forge refused the read: {said}");
                    }
                    (false, _) => {
                        g.why = format!("{repo}: the forge did not answer in {secs}s");
                        down.clone_from(&g.why);
                    }
                }
            }
        }
        g
    };
    dirs.iter().map(&mut read).collect()
}

/// The Forgejo repo a checkout lands on: the checkout's own remote, or, with no checkout here or no
/// listed remote, the project map's forgejo slug of the repo named for that path when it has no
/// GitHub one. None for a repo on GitHub, which the bot's grant does not touch.
fn repo_of(map: &Value, hosts: &Hosts, dir: &str) -> Option<String> {
    if std::path::Path::new(dir).is_dir() {
        match remote::forge_remote(dir, hosts, &remote::state_dir()) {
            Ok((_, repo)) => return Some(repo),
            Err(NotForgejo::GitHub) => return None,
            Err(NotForgejo::Unlisted) => {}
        }
    }
    let tracker = map.at("trackers").at(map.at("paths").str_at(dir));
    let (slug, host) = (
        tracker.str_at("forgejo"),
        map.at("forges").str_at("forgejo"),
    );
    (!slug.is_empty()
        && tracker.str_at("github").is_empty()
        && hosts.0.split_whitespace().any(|h| h == host))
    .then(|| format!("{host}/{slug}"))
}

/// How long one read of the forge bot's grant on a repo may take, seconds (one try); a forge that
/// misses it skips the rest of the probe's reads.
const GRANT_READ_SECS: &str = "10"; // mechanism: one read's guard

/// The live read of `dirs`, or of every checkout the map lists when there are none.
fn read(dirs: &[String]) -> Vec<Grant> {
    let map = sys::project_map();
    let hosts = Hosts::from_env();
    let secs = GRANT_READ_SECS.to_string();
    let bot = sys::var("DISPATCH_FORGE_BOT").unwrap_or_default();
    let listed: Vec<String> = map
        .at("paths")
        .entries()
        .iter()
        .map(|(k, _)| k.clone())
        .collect();
    let mut token = String::new();
    let ask = |repo: &str| {
        let mut c = match client_for(repo, &token) {
            Ok(c) => c,
            Err(f) if f.rc == 2 => return Asked::Unlisted(f.err),
            Err(f) => return Asked::NoToken(f.err),
        };
        token.clone_from(&c.token);
        c.gate_tries = 1;
        let r = c.get(
            repo,
            &format!("collaborators/{bot}/permission"),
            &["--max-time".into(), secs.clone()],
        );
        Asked::Body(r.rc == 0, String::from_utf8_lossy(&r.body).into_owned())
    };
    let dirs = if dirs.is_empty() { &listed } else { dirs };
    grants(dirs, |d| repo_of(&map, &hosts, d), ask, &secs)
}

fn cache() -> PathBuf {
    PathBuf::from(sys::var("DISPATCH_GRANT_CACHE").unwrap_or_default())
}

/// The item's repo and the bot's grant on it, `<repo> <permission>`, when that is less than write.
/// From the last probe's grants, where a checkout that probe did not read holds nothing; with no
/// probe ever kept on this machine, its one repo is read live.
pub(crate) fn below_write(dir: &str) -> Option<String> {
    if dir.is_empty() {
        return None;
    }
    let held = match std::fs::read_to_string(cache()) {
        Ok(kept) => kept.lines().find_map(|l| {
            let mut f = l.split('|');
            (f.next() == Some(dir)).then(|| f.next().unwrap_or("").to_string())
        }),
        Err(_) => read(&[dir.to_string()])
            .pop()
            .and_then(|g| g.held.map(|(r, p)| format!("{r} {p}"))),
    };
    held.filter(|h| matches!(h.rsplit(' ').next(), Some("none" | "read")))
}

/// Keep every checkout's grant for this machine's later reads, and log the unread ones.
fn keep() -> Result<(), String> {
    let all = read(&[]);
    let unread: Vec<&str> = all
        .iter()
        .map(|g| g.why.as_str())
        .filter(|w| !w.is_empty())
        .collect();
    if !unread.is_empty() {
        sys::logline(&format!(
            "probe: the forge bot's grant is unread on: {} (no worker is kept from those repos this pass)",
            unread.join("; ")
        ));
    }
    let text: String = all.iter().map(|g| g.line() + "\n").collect();
    let to = cache();
    std::fs::create_dir_all(to.parent().unwrap_or(&to))
        .and_then(|()| agent_core::files::replace(&to, &text))
        .map_err(|e| format!("bot-grants: {}: {e}", to.display()))
}

pub(crate) const OPS: &Ops = &[("bot-grants", &[], 0, |_| keep().map(|()| 0))];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn dirs(n: &[&str]) -> Vec<String> {
        n.iter().map(|d| d.to_string()).collect()
    }

    fn lines(asked: impl FnMut(&str) -> Asked) -> Vec<String> {
        let of = |d: &str| (d != "/gh").then(|| format!("forge.lan/o{d}"));
        let all = grants(&dirs(&["/gh", "/a", "/b"]), of, asked, "10");
        all.iter().map(Grant::line).collect()
    }

    #[test]
    fn each_checkout_s_grant_is_kept_and_a_github_one_has_none() {
        let got = lines(|_| Asked::Body(true, r#"{"permission":"read"}"#.into()));
        assert_eq!(
            got,
            ["/gh||", "/a|forge.lan/o/a read|", "/b|forge.lan/o/b read|"]
        );
    }

    #[test]
    fn a_refused_read_is_that_repo_s_alone_and_a_silent_forge_ends_the_reads() {
        let refused = lines(|_| Asked::Body(false, r#"{"message":"no|such\nuser"}"#.into()));
        assert_eq!(
            refused[2],
            "/b||forge.lan/o/b: the forge refused the read: no such user"
        );
        assert_eq!(
            lines(|_| Asked::Unlisted("not listed".into()))[2],
            "/b||forge.lan/o/b: not listed"
        );
        let mut asks = 0;
        let silent = lines(|_| {
            asks += 1;
            Asked::Body(false, String::new())
        });
        assert_eq!(
            silent[1],
            "/a||forge.lan/o/a: the forge did not answer in 10s"
        );
        assert_eq!(
            silent[2],
            "/b||forge.lan/o/b: skipped, forge.lan/o/a: the forge did not answer in 10s"
        );
        assert_eq!(asks, 1);
        assert!(lines(|_| Asked::NoToken("no forge token".into()))[2].contains("skipped, "));
        assert!(lines(|_| Asked::Body(true, "{}".into()))[1]
            .ends_with("no permission in the forge's answer"));
    }

    #[test]
    fn with_no_checkout_the_map_s_forgejo_slug_names_the_repo_unless_it_is_on_github() {
        let map = json::parse(
            r#"{"forges":{"forgejo":"forge.lan"},"paths":{"/none/a":"a","/none/b":"b"},
            "trackers":{"a":{"forgejo":"o/a"},"b":{"forgejo":"o/b","github":"o/b"}}}"#,
        )
        .unwrap();
        let hosts = Hosts("forge.lan\n".into());
        assert_eq!(
            repo_of(&map, &hosts, "/none/a").as_deref(),
            Some("forge.lan/o/a")
        );
        assert_eq!(repo_of(&map, &hosts, "/none/b"), None);
        assert_eq!(repo_of(&map, &hosts, "/none/c"), None);
        // NEGATIVE CONTROL: a host the fleet does not list gets no token.
        assert_eq!(repo_of(&map, &Hosts("other.lan".into()), "/none/a"), None);
    }

    #[test]
    fn a_kept_grant_below_write_is_named_and_one_not_read_holds_nothing() {
        let s = Scratch::new("grants");
        let f = s.0.join("bot-grants");
        write(&f, "/a|h/o/a read|\n/b|h/o/b write|\n/c||h/o/c: skipped\n");
        std::env::set_var("DISPATCH_GRANT_CACHE", &f);
        assert_eq!(below_write("/a").as_deref(), Some("h/o/a read"));
        for d in ["/b", "/c", "/d", ""] {
            assert_eq!(below_write(d), None, "{d}");
        }
    }
}
