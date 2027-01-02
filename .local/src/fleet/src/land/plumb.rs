//! A landing's small reads over text and git.

use std::process::Stdio;

/// `tail -n 1` of the text as `$(...)` reads it: its last line, a final newline aside.
pub fn lastline(s: &str) -> &str {
    let s = s.strip_suffix('\n').unwrap_or(s);
    s.rsplit('\n').next().unwrap_or("")
}

/// The last-line errors that are the connection's, not the request's: a read that hit one is
/// read again (the checks steps, the PR ops). "the proxy in front of Forgejo refused" is agent-core's
/// forge/api.rs wording; reword both together.
const NET_ERRORS: [&str; 13] = [
    "connection reset by peer",
    "Connection reset by peer",
    "connection refused",
    "Connection refused",
    "i/o timeout",
    "TLS handshake timeout",
    "context deadline exceeded",
    "unexpected EOF",
    "HTTP 500",
    "HTTP 502",
    "HTTP 503",
    "HTTP 504",
    "the proxy in front of Forgejo refused",
];

/// The API error `text` (a gh or forge call's output) ends on a network error.
pub fn net_error(text: &str) -> bool {
    let last = lastline(text);
    NET_ERRORS.iter().any(|e| last.contains(e))
}

/// A line of a `git push` output that says nothing of why it was refused: git's own summary,
/// its hints, the `To <remote>` line and blank lines.
fn push_noise(line: &str) -> bool {
    if line.starts_with("error: failed to push some refs") || line.starts_with("hint: ") {
        return true;
    }
    if let Some(rest) = line.strip_prefix("To ") {
        let token = rest.split(' ').next().unwrap_or("");
        if token
            .char_indices()
            .any(|(i, c)| i > 0 && (c == ':' || c == '/'))
        {
            return true;
        }
    }
    line.chars()
        .all(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r'))
}

/// Why a `git push` was refused, from its whole output: past git's own summary and hints, the
/// first line naming an error, a fatal, a rejection, a denial or a failure, else the last line
/// left, else the output's last line (ar-8482: the hook's own reason, never git's summary).
pub fn push_why(out: &str) -> String {
    let rest: Vec<&str> = out.split('\n').filter(|l| !push_noise(l)).collect();
    let named = rest.iter().find(|l| {
        let l = l.to_ascii_lowercase();
        ["error", "fatal", "rejected", "denied", "fail"]
            .iter()
            .any(|w| l.contains(w))
    });
    match named.or(rest.last()) {
        Some(l) => l.to_string(),
        None => lastline(out).to_string(),
    }
}

/// The forge an owner is wanted on: GitHub only, Forgejo (anything not github.com) only, or either.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Forge {
    Gh,
    Fj,
    Any,
}

/// The owner in a remote URL (`https://host/<owner>/<repo>`, `git@host:<owner>/<repo>`), when
/// the URL is on `forge`: the run of characters with no `/` or `:` before its last `/`.
pub fn url_owner(url: &str, forge: Forge) -> Option<&str> {
    let on_gh = url.contains("github.com");
    if (forge == Forge::Gh && !on_gh) || (forge == Forge::Fj && on_gh) {
        return None;
    }
    let (head, repo) = url.rsplit_once('/')?;
    if repo.is_empty() {
        return None;
    }
    let start = head.rfind(['/', ':'])?;
    Some(&head[start + 1..]).filter(|o| !o.is_empty())
}

/// The owner of DIR's origin on `forge`, None with no origin or one on another forge.
pub fn origin_owner(dir: &str, forge: Forge) -> Option<String> {
    url_owner(&origin_url(dir)?, forge).map(str::to_string)
}

/// DIR's origin URL, None with no origin.
pub fn origin_url(dir: &str) -> Option<String> {
    agent_core::forge::remote::git_via(
        fleet_base::output,
        dir,
        &["config", "--get", "remote.origin.url"],
    )
    .ok()
}

/// The first worktree in `git worktree list --porcelain` output that has `branch` checked out.
pub fn porcelain_worktree<'a>(porcelain: &'a str, branch: &str) -> Option<&'a str> {
    let want = format!("branch refs/heads/{branch}");
    let mut path = "";
    for line in porcelain.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            path = p;
        } else if line == want {
            return Some(path);
        }
    }
    None
}

/// The worktree of the current directory's repo that has `branch` checked out.
pub fn branch_worktree(branch: &str) -> Option<String> {
    let out = fleet_base::output(
        agent_core::forge::remote::git_cmd("", &["worktree", "list", "--porcelain"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()?;
    porcelain_worktree(&String::from_utf8_lossy(&out.stdout), branch).map(str::to_string)
}

/// The worktree a landing from the mapped clone works in: the one that has `branch` checked out,
/// else a detached one cut at `oid` in `path` (ar-11102: a headless land finds none for a branch
/// built on another host). A holder whose directory is gone is passed over. One at another commit
/// is still entered, so own_head refuses rather than merge past commits nobody pushed. A worktree,
/// not agent-land's sparse clone, since the dups gate takes only a tree of the stowed repo;
/// detached, so a local branch of that name never moves. The line saying which goes to stderr.
/// The caller removes a tree cut here.
pub fn head_worktree(branch: &str, oid: &str, path: &str) -> Result<String, String> {
    if let Some(p) = branch_worktree(branch).filter(|p| std::path::Path::new(p).is_dir()) {
        eprintln!("home: entered {p}, the worktree on {branch}");
        return Ok(p);
    }
    let out = fleet_base::output(
        agent_core::forge::remote::git_cmd("", &["worktree", "add", "-q", "--detach", path, oid])
            .stdin(Stdio::null()),
    )
    .map_err(|e| format!("git worktree add did not run: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "no worktree holds {branch}, and cutting one at its head failed: {}",
            lastline(&why)
        ));
    }
    eprintln!("home: cut {path} at the PR head, no worktree holding {branch}");
    Ok(path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lastline_is_tails() {
        assert_eq!(lastline("a\nb\n"), "b");
        assert_eq!(lastline("a\nb"), "b");
        assert_eq!(lastline("a\n\n"), "");
        assert_eq!(lastline(""), "");
    }

    #[test]
    fn net_error_reads_the_last_line_only() {
        for e in [
            "read: connection reset by peer",
            "dial tcp: Connection reset by peer",
            "connect: connection refused",
            "Connection refused",
            "dial tcp 1.2.3.4:443: i/o timeout",
            "net/http: TLS handshake timeout",
            "context deadline exceeded",
            "unexpected EOF",
            "HTTP 500: Internal Server Error",
            "HTTP 502: Bad Gateway",
            "HTTP 503",
            "gh: HTTP 504",
            "forgejo: the proxy in front of Forgejo refused the call",
        ] {
            assert!(net_error(&format!("first line\n{e}")), "{e}");
            assert!(
                net_error(&format!("first line\n{e}\n")),
                "{e} with its newline"
            );
        }
        for e in [
            "gh: Not Found (HTTP 404)",
            "API rate limit exceeded (HTTP 403)",
            "HTTP 501",
            "",
            "HTTP 502\nno checks reported on the branch",
        ] {
            assert!(!net_error(e), "{e:?}");
        }
    }

    #[test]
    fn push_why_names_the_hooks_reason_not_gits_summary() {
        let out = "remote: checking\nremote: error: GH006: Protected branch update failed\nTo github.com:o/r.git\n ! [remote rejected] b -> b (protected branch hook declined)\nerror: failed to push some refs to 'github.com:o/r.git'\nhint: see docs\n";
        assert_eq!(
            push_why(out),
            "remote: error: GH006: Protected branch update failed"
        );
        // NEGATIVE CONTROL: with no line naming a cause, the last line left, never git's summary
        let out = "remote: one\nremote: two\nTo https://example.com/o/r\nerror: failed to push some refs to 'x'\n";
        assert_eq!(push_why(out), "remote: two");
        // all noise: the output's own last line
        assert_eq!(push_why("hint: a\nhint: b\n"), "hint: b");
        assert_eq!(push_why(""), "");
        // a "To" line with no remote is no noise
        assert_eq!(push_why("To do\n\n"), "To do");
        assert_eq!(push_why("Fatal: denied\n"), "Fatal: denied");
    }

    #[test]
    fn url_owner_reads_both_url_forms_on_the_forge_asked() {
        let gh = "git@github.com:kb/dotfiles.git";
        let fj = "https://forge.example/team/repo";
        assert_eq!(url_owner(gh, Forge::Any), Some("kb"));
        assert_eq!(url_owner(gh, Forge::Gh), Some("kb"));
        assert_eq!(url_owner(gh, Forge::Fj), None);
        assert_eq!(url_owner(fj, Forge::Fj), Some("team"));
        assert_eq!(url_owner(fj, Forge::Gh), None);
        assert_eq!(url_owner("https://github.com/o/r", Forge::Gh), Some("o"));
        for bad in ["", "repo", "o/r", "https://h/o/", "https://h//r"] {
            assert_eq!(url_owner(bad, Forge::Any), None, "{bad:?}");
        }
    }

    #[test]
    fn origin_owner_reads_the_checkouts_origin() {
        let s = fleet_base::test_util::Scratch::new("land-owner");
        let dir = s.0.to_str().unwrap();
        let git = |args: &[&str]| agent_core::git_fixture::git(dir, args);
        git(&["init", "-q"]);
        assert_eq!(origin_owner(dir, Forge::Any), None, "no origin");
        git(&["remote", "add", "origin", "git@github.com:kb/dotfiles.git"]);
        assert_eq!(origin_owner(dir, Forge::Gh).as_deref(), Some("kb"));
        assert_eq!(origin_owner(dir, Forge::Fj), None);
        assert_eq!(origin_owner(&format!("{dir}/missing"), Forge::Any), None);
    }

    #[test]
    fn porcelain_worktree_takes_the_first_holder() {
        let p = "worktree /a\nHEAD 1\nbranch refs/heads/main\n\nworktree /b\nHEAD 2\nbranch refs/heads/feat\n\nworktree /c\nHEAD 3\nbranch refs/heads/feat\n\nworktree /d\nHEAD 4\ndetached\n";
        assert_eq!(porcelain_worktree(p, "feat"), Some("/b"));
        assert_eq!(porcelain_worktree(p, "main"), Some("/a"));
        assert_eq!(porcelain_worktree(p, "fea"), None);
        assert_eq!(porcelain_worktree(p, "gone"), None);
    }

    #[test]
    fn a_to_line_is_gits_own_only_when_it_names_a_remote() {
        assert!(push_noise("To github.com:o/r.git"));
        assert!(push_noise("To forge/o"));
        assert!(push_noise(" \t"));
        // a hook's own words keep their line
        assert!(!push_noise("To push here ask o/r"));
        assert!(!push_noise("To :x"));
        assert_eq!(
            push_why("To push here ask o/r\nTo github.com:o/r.git\n"),
            "To push here ask o/r"
        );
    }
}
