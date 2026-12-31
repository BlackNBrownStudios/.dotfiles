//! The shallow bare mirror an uncloned repo is read at.

use super::{die, MIRROR_REF, R};
use agent_core::files::{flock_within, Mode};
use project_map::Registry;
use std::path::Path;
use std::process::{Command, Stdio};

/// Measured: a whole run, its fetch included, took 1 to 10 s for each of the five uncloned repos,
/// cold and warm (2026-12-18).
const WAIT_S: u64 = 120; // mechanism: a hang guard on the lock wait and on one fetch

/// The shallow bare mirror of an uncloned repo, fetched now: the repo key's `forgejo` slug on
/// project-map's `forges.forgejo` host, else its `github` slug on github.com, at its `branch` (else
/// the remote's HEAD), one per repo key under STAGE_CHECK_MIRRORS. The fetch runs over this host's
/// credentials (origin-repo.sh host_creds, here [`creds`]) with LFS smudge off, under a lock per mirror, so
/// overlapping runs wait their turn instead of failing on git's ref or shallow lock. A failed fetch
/// exits 2: a stale mirror is never judged as today's tree.
pub(super) fn mirror_repo(reg: &Registry, name: &str, checkout: &str) -> R<String> {
    let key = reg.repo_name(name);
    let host = reg.forge_host("forgejo").unwrap_or("");
    let (fj, gh) = (reg.field(key, "forgejo"), reg.field(key, "github"));
    let url = if reg.tracker(key).is_none() {
        String::new()
    } else if !fj.is_empty() && !host.is_empty() {
        format!("https://{host}/{fj}.git")
    } else if !gh.is_empty() {
        format!("https://github.com/{gh}.git")
    } else {
        String::new()
    };
    if url.is_empty() {
        return Err(die(&format!("{checkout} is not checked out here, and project-map gives \"{key}\" no forgejo or github slug to fetch it from")));
    }
    let branch = reg.field(key, "branch");
    let base = crate::env_set("STAGE_CHECK_MIRRORS").unwrap_or_else(|| {
        let cache = crate::var_or(
            "XDG_CACHE_HOME",
            &format!("{}/.cache", fleet_base::var("HOME")),
        );
        format!("{cache}/project-stage-check")
    });
    let leaf = Path::new(checkout)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let m = format!("{base}/{key}/{leaf}");
    if std::fs::create_dir_all(&m).is_err() {
        return Err(2);
    }
    let refspec = format!(
        "+{}:{MIRROR_REF}",
        if branch.is_empty() { "HEAD" } else { &branch }
    );
    let ok = fetch(&m, &url, &refspec, host);
    if !ok {
        return Err(die(&format!(
            "{checkout} is not checked out here, and the fetch of {url} into {m} failed"
        )));
    }
    Ok(m)
}

/// Fetch REFSPEC of URL into the bare mirror M on M's turn (`M.lock`), making it first when new.
fn fetch(m: &str, url: &str, refspec: &str, forgejo: &str) -> bool {
    let Ok(lock) = std::fs::File::create(format!("{m}.lock")) else {
        return false;
    };
    let Ok(Some(_turn)) = flock_within(lock, Mode::Exclusive, WAIT_S) else {
        return false;
    };
    let quiet = |c: &mut Command| {
        fleet_base::status(c.stdin(Stdio::null()).stdout(std::io::stderr()))
            .is_ok_and(|s| s.success())
    };
    if !Path::new(&format!("{m}/HEAD")).is_file()
        && !quiet(&mut agent_core::forge::remote::git_cmd(
            "",
            &["init", "-q", "--bare", m],
        ))
    {
        return false;
    }
    let secs = WAIT_S.to_string();
    let fetch = [
        &secs,
        "git",
        "-C",
        m,
        "fetch",
        "-q",
        "--depth",
        "1",
        "--no-tags",
        url,
        refspec,
    ];
    quiet(
        Command::new("timeout")
            .args(fetch)
            .env("GIT_LFS_SKIP_SMUDGE", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .envs(creds(url, forgejo)),
    )
}

/// The git config a fetch of URL needs here, as `GIT_CONFIG_*` pairs after the caller's: on the
/// Forgejo host, with a bot token on file, the credential helper that asks this checkout's
/// forgejo-token (origin-repo.sh so_forgejo_git_env, which keeps its own for wt and the hooks). A
/// GitHub URL is https already, so it needs none (host_creds only turns ssh remotes to https).
fn creds(url: &str, forgejo: &str) -> Vec<(String, String)> {
    let home = fleet_base::var("HOME");
    let token = crate::var_or(
        "FORGEJO_TOKEN_FILE",
        &format!("{home}/.config/forgejo/token"),
    );
    let has_token = std::fs::metadata(&token).is_ok_and(|m| m.len() > 0);
    let Ok(local) = fleet_base::checkout::local() else {
        return Vec::new();
    };
    if forgejo.is_empty() || !has_token || !url.starts_with(&format!("https://{forgejo}/")) {
        return Vec::new();
    }
    let bin = local
        .join("bin/forgejo-token")
        .to_string_lossy()
        .replace('\'', "'\\''");
    let helper = format!("!f() {{ [ \"$1\" = get ] || return 0; t=$(FORGEJO_TOKEN_RBW=false '{bin}') || return 1; printf 'username=token\\npassword=%s\\n' \"$t\"; }}; f");
    let key = format!("credential.https://{forgejo}.helper");
    let n: usize = fleet_base::var("GIT_CONFIG_COUNT").parse().unwrap_or(0);
    let pairs = [(key.clone(), String::new()), (key, helper)];
    let mut env: Vec<(String, String)> = (n..)
        .zip(pairs)
        .flat_map(|(i, (k, v))| {
            [
                (format!("GIT_CONFIG_KEY_{i}"), k),
                (format!("GIT_CONFIG_VALUE_{i}"), v),
            ]
        })
        .collect();
    env.push(("GIT_CONFIG_COUNT".into(), (n + 2).to_string()));
    env
}
