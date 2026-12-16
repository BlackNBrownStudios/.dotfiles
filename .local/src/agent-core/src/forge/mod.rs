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

/// Forgejo's MAX_RESPONSE_ITEMS caps every list page at 50, whatever `limit` asks for.
pub const PAGE: usize = 50; // mechanism: the server's page cap, not a choice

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
    fn a_repo_name_splits_at_its_first_slash() {
        assert_eq!(repo_host("git.example.test/o/r"), "git.example.test");
        assert_eq!(repo_path("git.example.test/o/r"), "o/r");
        // agent-land's issue search names `HOST/issues`: the path is `issues`
        assert_eq!(repo_path("git.example.test/issues"), "issues");
        assert_eq!((repo_host("bare"), repo_path("bare")), ("bare", "bare"));
    }
}
