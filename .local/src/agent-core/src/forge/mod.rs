//! The Forgejo client: which hosts a token may go to, which remote a checkout lands on, and the API
//! reads and writes, through curl with the token on its stdin. The one copy of these rules: the
//! fleet crate's `fleet-forge` bin is the CLI over it, and `.local/lib/origin-repo.sh` and
//! `.local/lib/forge-pr.sh` call that bin (`fleet_forge`) for every function this replaced
//! (so_forgejo_hosts, so_forge_remote, forge_canonical, so_forgejo_auth, so_forgejo_get, the PR,
//! statuses and checks reads). The seams are the env names the bash read: SO_FORGEJO_HOSTS,
//! AGENTCTL_CONF_DIR, FORGE_STATE_DIR, SO_CURL, SO_RBW, SO_FORGEJO_ENTRY, SO_FORGEJO_GATE_WAIT and SO_FORGEJO_GATE_TRIES.
//! A token the caller already read (SO_FORGEJO_TOKEN in bash) comes on fleet-forge's stdin.

pub mod api;
pub mod remote;

/// A commit's sha, or 7 or more characters of one.
pub fn is_sha(s: &str) -> bool {
    s.len() >= 7 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Forgejo's MAX_RESPONSE_ITEMS caps every list page at 50, whatever `limit` asks for.
pub const PAGE: usize = 50; // mechanism: the server's page cap, not a choice

/// An open PR nobody touched for this many days is old: `day-log show` counts it instead of
/// listing it, and the hubs' Day says how many there are.
pub const OPEN_DAYS: i64 = 7; // mechanism: display only

/// `[host/]owner/repo#N`, with a qualified DNS host when present: owner and repo each a forge name
/// (ASCII letters, digits, `_`, `.`, `-`), N digits. The one test of it; five drifted copies in the
/// fleet crate (each let a different set of stray characters through) call this one.
pub fn pr_ref(v: &str) -> bool {
    let name = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    };
    let Some((repo, n)) = v.split_once('#') else {
        return false;
    };
    let repo = match repo.split_once('/') {
        Some((host, bare)) if bare.contains('/') && host.contains('.') && name(host) => bare,
        _ => repo,
    };
    let Some((owner, name_part)) = repo.split_once('/') else {
        return false;
    };
    name(owner) && name(name_part) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
}

/// The host of a `HOST/OWNER/REPO` name: up to its first `/` (the whole name when it has none).
pub fn repo_host(repo: &str) -> &str {
    repo.split('/').next().unwrap_or(repo)
}

/// The `OWNER/REPO` part of a `HOST/OWNER/REPO` name: past its first `/` (the whole name when it has
/// none), as the API URL takes it.
pub fn repo_path(repo: &str) -> &str {
    repo.split_once('/').map_or(repo, |(_, r)| r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pr_ref_is_owner_slash_repo_hash_digits() {
        assert!(pr_ref("kb/dotfiles#12") && pr_ref("kblack0610/.dotfiles-private#358"));
        assert!(pr_ref("Some_Org/re.po-x#1"));
        assert!(pr_ref("git.example.test/kblack0610/.dotfiles-private#793"));
        // NEGATIVE CONTROLS: a missing part, a stray separator, whitespace, a non-digit number
        for bad in [
            "dotfiles#12",
            "kb/dotfiles#",
            "kb/dotfiles",
            "/r#1",
            "o/#1",
            "o/r/x#1",
            "o#x/r#1",
            "o/r#1#2",
            "kb/dot files#1",
            "o r/x#1",
            "o/r#1a",
            "o/r# 1",
            "o/r#1\n",
            "h/o/r#1",
        ] {
            assert!(!pr_ref(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_repo_name_splits_at_its_first_slash() {
        assert_eq!(repo_host("git.example.test/o/r"), "git.example.test");
        assert_eq!(repo_path("git.example.test/o/r"), "o/r");
        // agent-land's issue search names `HOST/issues`: the path is `issues`
        assert_eq!(repo_path("git.example.test/issues"), "issues");
        assert_eq!((repo_host("bare"), repo_path("bare")), ("bare", "bare"));
    }
}
