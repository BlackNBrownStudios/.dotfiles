//! The agent store's two remotes as store-remote.sh reaches them: the conf that names them, and git
//! run the way its `net` runs it (origin over ssh with the deploy key, backup through git's own
//! credential helper, both bounded by ssh's connect timeout and git's low-speed limit).

use agent_core::forge::remote::git_cmd;
use std::path::Path;
use std::process::Command;

/// The store's env file: CONF, else STORE_SYNC_CONF, else `<home>/.config/agentctl/store.env`.
pub(crate) fn conf_path(home: &str) -> String {
    crate::var_or(
        "CONF",
        &crate::var_or(
            "STORE_SYNC_CONF",
            &format!("{home}/.config/agentctl/store.env"),
        ),
    )
}

/// The deploy key origin is reached with: SSH_KEY, else STORE_SYNC_SSH_KEY, else `<home>/.ssh/id_agent_sync`.
pub(crate) fn key_path(home: &str) -> String {
    crate::var_or(
        "SSH_KEY",
        &crate::var_or("STORE_SYNC_SSH_KEY", &format!("{home}/.ssh/id_agent_sync")),
    )
}

/// STORE_PRIMARY_URL and STORE_BACKUP_URL from the store's env file (store-remote's load_conf), empty when
/// it names none or cannot be read.
pub(crate) fn urls(conf: &str) -> (String, String) {
    let text = std::fs::read_to_string(conf).unwrap_or_default();
    let get = |k: &str| {
        text.lines()
            .filter_map(|l| l.trim().strip_prefix("export ").or(Some(l.trim())))
            .filter_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .next_back()
            .map(|v| unquote(v.trim()))
            .unwrap_or_default()
    };
    (get("STORE_PRIMARY_URL"), get("STORE_BACKUP_URL"))
}

/// A shell word as `printf %q` or a hand edit writes it: backslash escapes the next character, quotes group.
fn unquote(w: &str) -> String {
    let (mut out, mut q, mut esc) = (String::new(), None, false);
    for ch in w.chars() {
        match (esc, q, ch) {
            (true, _, _) => {
                out.push(ch);
                esc = false;
            }
            (false, None | Some('"'), '\\') => esc = true,
            (false, None, '"' | '\'') => q = Some(ch),
            (false, Some(c), _) if c == ch => q = None,
            _ => out.push(ch),
        }
    }
    out
}

/// store-remote.sh's `mux_path`: the ControlPath store-sync's own calls share, one per key and cgroup, so a
/// unit's connection never outlives its cgroup in another's; None with no runtime dir.
fn mux_path(key: &str) -> Option<String> {
    let run = crate::env_set("XDG_RUNTIME_DIR")?;
    let cg = std::fs::read("/proc/self/cgroup")
        .map(|b| format!("-{}", crate::sandbox::cksum(&b)))
        .unwrap_or_default();
    Some(format!(
        "{run}/store-ssh-%C-{}{cg}",
        crate::sandbox::cksum(key.as_bytes())
    ))
}

/// store-remote.sh's `ssh_cmd`: origin with the deploy key when it exists; `mux` shares store-sync's
/// connection (ControlMaster), which a lone probe leaves out.
pub(crate) fn ssh_cmd(remote: &str, key: &str, mux: bool) -> String {
    const CONNECT_TIMEOUT_S: u32 = 10; // mechanism: store-remote.sh's CONNECT_TIMEOUT_S
    const MUX_PERSIST_S: u32 = 60; // mechanism: a connection cache lifetime, not a wait
    let key = if remote == "origin" && Path::new(key).is_file() {
        key
    } else {
        ""
    };
    let mut c = format!(
        "ssh -T -o BatchMode=yes -o ConnectTimeout={CONNECT_TIMEOUT_S} -o StrictHostKeyChecking=accept-new"
    );
    if let Some(m) = mux.then(|| mux_path(key)).flatten() {
        let q = agent_core::conf::shell_quote(&m);
        c.push_str(&format!(" -o ControlMaster=auto -o ControlPath={q} -o ControlPersist={MUX_PERSIST_S} -o ServerAliveInterval=3 -o ServerAliveCountMax=3"));
    }
    if !key.is_empty() {
        c.push_str(&format!(
            " -i {} -o IdentitiesOnly=yes",
            agent_core::conf::shell_quote(key)
        ));
    }
    c
}

/// store-remote.sh's NO_DETACHED_EXPIRE: a git's own maintenance expires no reflog, so it takes no HEAD.lock
/// outside store-sync's sync lock (the sync expires the reflog under it).
pub(crate) const NO_DETACHED_EXPIRE: [&str; 6] = [
    "-c",
    "maintenance.reflog-expire.auto=0",
    "-c",
    "gc.reflogExpire=never",
    "-c",
    "gc.reflogExpireUnreachable=never",
];

/// store-remote.sh's `net`: git for `remote`, its arguments still to add.
pub(crate) fn net(remote: &str, key: &str, mux: bool) -> Command {
    let mut g = git_cmd("", &[]);
    g.env("GIT_TERMINAL_PROMPT", "0")
        .args(NO_DETACHED_EXPIRE)
        .args([
            "-c",
            &format!("core.sshCommand={}", ssh_cmd(remote, key, mux)),
            "-c",
            "http.lowSpeedLimit=1",
            "-c",
            "http.lowSpeedTime=15",
        ]);
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_read_the_last_assignment_unquoted() {
        let d = std::env::temp_dir().join(format!("store-remote-{}", std::process::id()));
        std::fs::write(
            &d,
            "STORE_PRIMARY_URL=x\nexport STORE_PRIMARY_URL=\"a b\"\nSTORE_BACKUP_URL='c'\n",
        )
        .unwrap();
        assert_eq!(urls(&d.display().to_string()), ("a b".into(), "c".into()));
        let _ = std::fs::remove_file(d);
    }

    #[test]
    fn backup_never_carries_the_key() {
        let key = fleet_base::checkout::own_exe()
            .unwrap()
            .display()
            .to_string();
        assert!(ssh_cmd("origin", &key, false).contains(" -i "));
        assert!(!ssh_cmd("backup", &key, false).contains(" -i "));
    }
}
