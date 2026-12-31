//! How a store's remotes are reached, for store-sync and fleet-node's needs: the conf's URLs, the ssh command
//! with the store's deploy key and a shared connection, and the git that talks to a remote. fleet-lease's bash
//! reads the same rules from `.local/lib/store-remote.sh` until it is ported.

use std::path::Path;
use std::process::{Command, Stdio};

/// Keeps git's detached maintenance from expiring a reflog outside the sync lock; the timer's pass expires it
/// (setup::tidy_git_dir).
pub(crate) const NO_DETACHED_EXPIRE: [&str; 6] = [
    "-c",
    "maintenance.reflog-expire.auto=0",
    "-c",
    "gc.reflogExpire=never",
    "-c",
    "gc.reflogExpireUnreachable=never",
];

/// ssh's connect timeout: a dead remote costs seconds, not a TCP timeout.
const CONNECT_TIMEOUT_S: u32 = 10; // mechanism: a bound on one connect, not an operator choice
/// How long a shared connection outlives its last call; a call after it connects again.
const MUX_PERSIST_S: u32 = 60; // mechanism: a connection cache lifetime, not a wait

/// STORE_PRIMARY_URL and STORE_BACKUP_URL from the store's env file, empty when it names none or cannot be read.
pub(crate) fn urls(conf: &Path) -> (String, String) {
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

/// The ssh ControlPath for `key`, one per key and cgroup, so a unit's stop never kills a master another unit
/// shares; None without XDG_RUNTIME_DIR. `%C` is ssh's hash of the host and user.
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

/// git's core.sshCommand for `remote`: batch mode, the deploy key `key` for origin when the file exists, and with
/// `mux` a shared connection.
pub(crate) fn ssh_cmd(remote: &str, key: &str, mux: bool) -> String {
    let q = agent_core::conf::shell_quote;
    let key = if remote == "origin" && Path::new(key).is_file() {
        key
    } else {
        ""
    };
    let mut c = format!("ssh -T -o BatchMode=yes -o ConnectTimeout={CONNECT_TIMEOUT_S} -o StrictHostKeyChecking=accept-new");
    if let Some(m) = mux.then(|| mux_path(key)).flatten() {
        c.push_str(&format!(" -o ControlMaster=auto -o ControlPath={} -o ControlPersist={MUX_PERSIST_S} -o ServerAliveInterval=3 -o ServerAliveCountMax=3", q(&m)));
    }
    if !key.is_empty() {
        c.push_str(&format!(" -i {} -o IdentitiesOnly=yes", q(key)));
    }
    c
}

/// A git that talks to `remote`: no prompt, the ssh command, and git's low-speed limit, so a stalled transfer
/// ends in 15 s.
pub(crate) fn net(remote: &str, key: &str, mux: bool) -> Command {
    let mut c = Command::new("git");
    c.args(NO_DETACHED_EXPIRE)
        .arg("-c")
        .arg(format!("core.sshCommand={}", ssh_cmd(remote, key, mux)))
        .args(["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=15"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conf_url_is_its_last_line_less_quotes() {
        let d = std::env::temp_dir().join(format!("store-remote-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("store.env");
        std::fs::write(&f, "# c\nSTORE_PRIMARY_URL=a\nexport STORE_PRIMARY_URL=\"ssh://x/y\"\nSTORE_BACKUP_URL='b c'\n").unwrap();
        assert_eq!(urls(&f), ("ssh://x/y".into(), "b c".into()));
        assert_eq!(urls(&d.join("none")), (String::new(), String::new()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_origin_takes_the_key_and_only_when_it_exists() {
        let none = ssh_cmd("origin", "/nonexistent/key", false);
        assert_eq!(
            none,
            "ssh -T -o BatchMode=yes -o ConnectTimeout=10 -o StrictHostKeyChecking=accept-new"
        );
        let f = std::env::temp_dir().join(format!("store-remote-key-{}", std::process::id()));
        std::fs::write(&f, "k").unwrap();
        let k = f.to_string_lossy().into_owned();
        assert!(ssh_cmd("origin", &k, false).ends_with(&format!(" -i {k} -o IdentitiesOnly=yes")));
        assert!(!ssh_cmd("backup", &k, false).contains(" -i "));
        let _ = std::fs::remove_file(&f);
    }
}
