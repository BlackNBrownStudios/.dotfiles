//! The git config that carries this host's credentials to a git child, as `GIT_CONFIG_*` variables
//! after the ones the caller set: GitHub's ssh URLs turned to https (gh's token then answers), and a
//! listed Forgejo host's credential helper that asks this checkout's forgejo-token. agent-land,
//! the stage check's mirror fetch, wave-roll's tag fetch and `agent-core forge creds` build theirs here. origin-repo.sh's
//! github_over_https and so_forgejo_git_env are the bash twins wt and the hooks still use (P13e).

/// The ssh spellings of a GitHub URL that `url.https://github.com/.insteadOf` turns to https: a dispatched session has
/// no ssh-agent key, and git asks gh for the token over https.
pub const GITHUB_SSH: [&str; 3] = [
    "git@github.com:",
    "ssh://git@github.com/",
    "ssh://git@github.com:22/",
];

/// The variables that set git's config PAIRS after the N a caller set.
pub fn config_env(n: usize, pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let of = |(i, (key, value)): (usize, &(&str, &str))| {
        [
            (format!("GIT_CONFIG_KEY_{i}"), key.to_string()),
            (format!("GIT_CONFIG_VALUE_{i}"), value.to_string()),
        ]
    };
    let count = (
        "GIT_CONFIG_COUNT".to_string(),
        (n + pairs.len()).to_string(),
    );
    (n..).zip(pairs).flat_map(of).chain([count]).collect()
}

/// The config count the caller already set (`GIT_CONFIG_COUNT`), 0 for none.
pub fn caller_count() -> usize {
    fleet_base::var("GIT_CONFIG_COUNT").parse().unwrap_or(0)
}

/// The credential helper git runs under sh for a Forgejo host: forgejo-token of this checkout,
/// rbw off. None when no bot token is on file (`FORGEJO_TOKEN_FILE`, else
/// `~/.config/forgejo/token`) or this binary's checkout cannot be told.
pub fn forgejo_helper() -> Option<String> {
    let home = fleet_base::var("HOME");
    let token = fleet_base::var_or(
        "FORGEJO_TOKEN_FILE",
        &format!("{home}/.config/forgejo/token"),
    );
    if !std::fs::metadata(&token).is_ok_and(|m| m.len() > 0) {
        return None;
    }
    let bin = fleet_base::checkout::local()
        .ok()?
        .join("bin/forgejo-token")
        .to_string_lossy()
        .replace('\'', "'\\''");
    Some(format!("!f() {{ [ \"$1\" = get ] || return 0; t=$(FORGEJO_TOKEN_RBW=false '{bin}') || return 1; printf 'username=token\\npassword=%s\\n' \"$t\"; }}; f"))
}

/// The config pairs that give each of HOSTS HELPER as its only credential helper (an empty one
/// first clears any the user's config set).
pub fn helper_pairs(hosts: &[&str], helper: &str) -> Vec<(String, String)> {
    hosts
        .iter()
        .flat_map(|h| {
            let key = format!("credential.https://{h}.helper");
            [(key.clone(), String::new()), (key, helper.to_string())]
        })
        .collect()
}

/// so_forgejo_git_env: the variables that give each of HOSTS the bot token's helper, after the
/// caller's; none with no hosts or no token on file.
pub fn forgejo_env(hosts: &[&str]) -> Vec<(String, String)> {
    let Some(helper) = forgejo_helper().filter(|_| !hosts.is_empty()) else {
        return Vec::new();
    };
    let pairs = helper_pairs(hosts, &helper);
    let pairs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    config_env(caller_count(), &pairs)
}

/// host_creds: the variables a git child needs to reach GitHub over gh's token (when `gh_token`,
/// gh holds one here) and each listed Forgejo host (HOSTS) over the bot token, prompts off.
pub fn host_env(gh_token: bool, hosts: &[&str]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    if gh_token {
        pairs.extend(
            GITHUB_SSH.map(|from| ("url.https://github.com/.insteadOf".into(), from.into())),
        );
    }
    if let Some(helper) = forgejo_helper() {
        pairs.extend(helper_pairs(hosts, &helper));
    }
    let pairs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let mut env = config_env(caller_count(), &pairs);
    env.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_land_after_the_callers_and_count_them() {
        let env = config_env(2, &[("a.b", "1"), ("c.d", "")]);
        let want = [
            ("GIT_CONFIG_KEY_2", "a.b"),
            ("GIT_CONFIG_VALUE_2", "1"),
            ("GIT_CONFIG_KEY_3", "c.d"),
            ("GIT_CONFIG_VALUE_3", ""),
            ("GIT_CONFIG_COUNT", "4"),
        ];
        let got: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn a_helper_clears_the_users_first() {
        let p = helper_pairs(&["fj.example"], "!h");
        assert_eq!(
            p[0],
            ("credential.https://fj.example.helper".into(), String::new())
        );
        assert_eq!(
            p[1],
            ("credential.https://fj.example.helper".into(), "!h".into())
        );
    }
}
