//! What `/proc/<pid>/environ` and the claudes' `comm` say, read the way the bash lib did (no
//! environment of its own: the caller names the proc dir and the main account's dir).

use std::path::Path;

/// A value as `$(...)` hands it to the bash caller: without its trailing newlines.
fn trim_nl(mut v: &[u8]) -> &[u8] {
    while let [rest @ .., b'\n'] = v {
        v = rest;
    }
    v
}

/// The value of the first `name=` entry of a NUL-split environment; an entry the last NUL did not
/// end still counts, an empty one never matches.
pub fn env_of(environ: &[u8], name: &str) -> Option<Vec<u8>> {
    let key = [name.as_bytes(), b"="].concat();
    environ
        .split(|b| *b == 0)
        .find_map(|kv| kv.strip_prefix(key.as_slice()))
        .map(|v| trim_nl(v).to_vec())
}

/// That variable in process `pid`'s environment; none when the process or its environ is gone or
/// not ours to read, as an empty value is none to the bash.
pub fn proc_env(proc: &Path, pid: &str, name: &str) -> Option<Vec<u8>> {
    let environ = std::fs::read(proc.join(pid).join("environ")).ok()?;
    env_of(&environ, name)
}

/// The account dir as `accounts` spells it: one trailing slash off, empty for the main account.
pub fn norm_dir(main: &str, dir: &[u8]) -> Vec<u8> {
    let d = dir.strip_suffix(b"/").unwrap_or(dir);
    if d == main.as_bytes() {
        Vec::new()
    } else {
        d.to_vec()
    }
}

/// The CLAUDE_CONFIG_DIR the process runs under, empty for the main account.
pub fn config_dir_of(proc: &Path, main: &str, pid: &str) -> Vec<u8> {
    norm_dir(
        main,
        &proc_env(proc, pid, "CLAUDE_CONFIG_DIR").unwrap_or_default(),
    )
}

/// The ANTHROPIC_BASE_URL the process runs on (claude-lazer), empty for a process on an account.
pub fn gateway_of(proc: &Path, pid: &str) -> Vec<u8> {
    proc_env(proc, pid, "ANTHROPIC_BASE_URL").unwrap_or_default()
}

/// Each claude that spends an account, as (pid, config dir): a process whose `comm` is `claude`
/// and that runs on no gateway, in the order a shell glob of `/proc/[0-9]*` lists them.
pub fn live(proc: &Path, main: &str) -> Vec<(String, Vec<u8>)> {
    let mut pids: Vec<String> = std::fs::read_dir(proc)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with(|c: char| c.is_ascii_digit()))
        .collect();
    pids.sort();
    pids.into_iter()
        .filter(|pid| {
            std::fs::read_to_string(proc.join(pid).join("comm"))
                .is_ok_and(|c| c.lines().next().is_some_and(|l| l.trim() == "claude"))
        })
        .filter(|pid| gateway_of(proc, pid).is_empty())
        .map(|pid| {
            let dir = config_dir_of(proc, main, &pid);
            (pid, dir)
        })
        .collect()
}

/// The address an account's `.claude.json` says it is logged in as; empty when unknown.
/// Claude writes one `oauthAccount` with a string `emailAddress`; a file that repeats a key or holds
/// another type reads as unknown here (jq read the last duplicate and printed any type).
pub fn email_of(claude_json: &Path) -> String {
    std::fs::read_to_string(claude_json)
        .ok()
        .and_then(|s| crate::json::parse(&s))
        .and_then(|v| {
            v.get("oauthAccount")?
                .get("emailAddress")?
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn proc_with(root: &Path, pid: &str, comm: &str, environ: &[u8]) {
        write(&root.join(pid).join("comm"), comm);
        std::fs::write(root.join(pid).join("environ"), environ).unwrap();
    }

    #[test]
    fn env_of_takes_the_first_match_and_an_unterminated_last_entry() {
        let e = b"A=1\0CLAUDE_CONFIG_DIR=/x\0CLAUDE_CONFIG_DIR=/y\0\0LAST=z";
        assert_eq!(env_of(e, "CLAUDE_CONFIG_DIR").unwrap(), b"/x");
        assert_eq!(env_of(e, "LAST").unwrap(), b"z");
        assert_eq!(env_of(e, "A").unwrap(), b"1");
        assert_eq!(
            env_of(e, "CLAUDE_CONFIG"),
            None,
            "a prefix of a name is not it"
        );
        assert_eq!(env_of(b"", "A"), None);
        assert_eq!(
            env_of(b"ANTHROPIC_BASE_URL=\0", "ANTHROPIC_BASE_URL").unwrap(),
            b""
        );
        assert_eq!(
            env_of(b"A=v\n\n\0", "A").unwrap(),
            b"v",
            "trailing newlines go, as $(...)"
        );
    }

    #[test]
    fn norm_dir_drops_one_slash_and_the_main_dir() {
        assert_eq!(norm_dir("/h/.claude", b"/h/.claude/"), b"");
        assert_eq!(norm_dir("/h/.claude", b"/h/.claude"), b"");
        assert_eq!(norm_dir("/h/.claude", b"/h/.claude-b/"), b"/h/.claude-b");
        assert_eq!(norm_dir("/h/.claude", b"/h/.claude-b//"), b"/h/.claude-b/");
        assert_eq!(norm_dir("/h/.claude", b""), b"");
    }

    #[test]
    fn live_lists_claudes_off_the_gateway_by_pid_string() {
        let s = Scratch::new("live");
        let main = "/h/.claude";
        proc_with(&s.0, "20", "claude\n", b"CLAUDE_CONFIG_DIR=/h/.claude-b\0");
        proc_with(&s.0, "3", "claude\n", b"HOME=/h\0");
        proc_with(&s.0, "100", "claude\n", b"CLAUDE_CONFIG_DIR=/h/.claude/\0");
        proc_with(&s.0, "7", "claude\n", b"ANTHROPIC_BASE_URL=http://gw\0");
        proc_with(&s.0, "8", "bash\n", b"CLAUDE_CONFIG_DIR=/h/.claude-b\0");
        proc_with(&s.0, "9", "claude-lazer\n", b"");
        write(&s.0.join("self/comm"), "claude\n");
        write(&s.0.join("meminfo"), "x");
        std::fs::create_dir_all(s.0.join("10")).unwrap();
        let got: Vec<_> = live(&s.0, main)
            .into_iter()
            .map(|(p, d)| (p, String::from_utf8(d).unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                ("100".into(), "".into()),
                ("20".into(), "/h/.claude-b".into()),
                ("3".into(), "".into()),
            ],
            "a shell glob's order, the main account empty, no gateway claude, no other comm"
        );
    }

    #[test]
    fn a_process_whose_environ_is_unreadable_is_on_the_main_account_and_no_gateway() {
        let s = Scratch::new("noenv");
        write(&s.0.join("5/comm"), "claude\n");
        assert_eq!(live(&s.0, "/h/.claude"), [("5".to_string(), Vec::new())]);
        assert_eq!(gateway_of(&s.0, "5"), b"");
        assert_eq!(config_dir_of(&s.0, "/h/.claude", "99"), b"");
    }

    #[test]
    fn email_of_reads_the_oauth_account_and_is_empty_for_anything_else() {
        let s = Scratch::new("email");
        let f = s.0.join(".claude.json");
        assert_eq!(email_of(&f), "", "no file");
        write(&f, "not json");
        assert_eq!(email_of(&f), "");
        write(&f, r#"{"oauthAccount":{"emailAddress":null}}"#);
        assert_eq!(email_of(&f), "");
        write(&f, r#"{"x":1}"#);
        assert_eq!(email_of(&f), "");
        write(&f, r#"{"oauthAccount":{"emailAddress":"a@b.c","x":1}}"#);
        assert_eq!(email_of(&f), "a@b.c");
    }
}
