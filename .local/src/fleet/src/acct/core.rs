//! What `/proc/<pid>/environ` and the claudes' `comm` say, through agent-core's account reader (no
//! environment of its own: the caller names the proc dir and `$HOME`, whose `.claude` is the main
//! account's dir).

use agent_core::account;
use std::path::Path;

/// A pid as `/proc` names one; a name that is no number is no process.
fn pid_of(pid: &str) -> Option<u32> {
    pid.parse().ok()
}

/// The ANTHROPIC_BASE_URL the process runs on (claude-lazer), empty for a process on an account.
pub fn gateway_of(proc: &Path, pid: &str) -> String {
    pid_of(pid).map_or(String::new(), |p| {
        account::env_of(proc, p, "ANTHROPIC_BASE_URL")
    })
}

/// The CLAUDE_CONFIG_DIR the process runs under, empty for the main account.
pub fn config_dir_of(proc: &Path, home: &Path, pid: &str) -> String {
    pid_of(pid).map_or(String::new(), |p| account::config_dir_of(proc, p, home))
}

/// Each claude that spends an account, as (pid, config dir): a process whose `comm` is `claude`
/// and that runs on no gateway, in the order a shell glob of `/proc/[0-9]*` lists them.
pub fn live(proc: &Path, home: &Path) -> Vec<(String, String)> {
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
            let dir = config_dir_of(proc, home, &pid);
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
        .and_then(|s| fleet_base::json::parse(&s))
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
    use fleet_base::test_util::{write, Scratch};

    fn proc_with(root: &Path, pid: &str, comm: &str, environ: &[u8]) {
        write(&root.join(pid).join("comm"), comm);
        std::fs::write(root.join(pid).join("environ"), environ).unwrap();
    }

    #[test]
    fn live_lists_claudes_off_the_gateway_by_pid_string() {
        let s = Scratch::new("live");
        let home = Path::new("/h");
        proc_with(&s.0, "20", "claude\n", b"CLAUDE_CONFIG_DIR=/h/.claude-b\0");
        proc_with(&s.0, "3", "claude\n", b"HOME=/h\0");
        proc_with(&s.0, "100", "claude\n", b"CLAUDE_CONFIG_DIR=/h/.claude/\0");
        proc_with(&s.0, "7", "claude\n", b"ANTHROPIC_BASE_URL=http://gw\0");
        proc_with(&s.0, "8", "bash\n", b"CLAUDE_CONFIG_DIR=/h/.claude-b\0");
        proc_with(&s.0, "9", "claude-lazer\n", b"");
        write(&s.0.join("self/comm"), "claude\n");
        write(&s.0.join("meminfo"), "x");
        std::fs::create_dir_all(s.0.join("10")).unwrap();
        assert_eq!(
            live(&s.0, home),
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
        assert_eq!(
            live(&s.0, Path::new("/h")),
            [("5".to_string(), String::new())]
        );
        assert_eq!(gateway_of(&s.0, "5"), "");
        assert_eq!(config_dir_of(&s.0, Path::new("/h"), "99"), "");
        assert_eq!(config_dir_of(&s.0, Path::new("/h"), "../x"), "");
    }

    #[test]
    fn one_process_names_its_account_dir_as_the_accounts_file_spells_it_and_its_gateway() {
        let s = Scratch::new("one");
        let home = Path::new("/h");
        proc_with(
            &s.0,
            "7",
            "claude\n",
            b"A=1\0CLAUDE_CONFIG_DIR=/h/.claude-alt/\0",
        );
        proc_with(
            &s.0,
            "8",
            "claude\n",
            b"ANTHROPIC_BASE_URL=https://llm.example\0",
        );
        assert_eq!(config_dir_of(&s.0, home, "7"), "/h/.claude-alt");
        assert_eq!(config_dir_of(&s.0, home, "8"), "");
        assert_eq!(gateway_of(&s.0, "8"), "https://llm.example");
        assert_eq!(gateway_of(&s.0, "7"), "");
        assert_eq!(gateway_of(&s.0, "99"), "");
        assert_eq!(gateway_of(&s.0, "../x"), "");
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
