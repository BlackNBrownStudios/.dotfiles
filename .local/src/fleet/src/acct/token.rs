//! Setup tokens: `token`, `token push`, `token-prefix` and `check tokens`. Each account signs in
//! only with its `claude-oauth-<name>` token in rbw, or, on a machine whose rbw is locked, the 0600
//! copy `token push` left in the token dir.

use super::accounts::{stdout_of, which, Ctx};
use agent_core::conf::shell_quote;
use std::io::Write;
use std::process::{Command, Stdio};

/// The rbw entry an account's setup token lives in.
pub const TOKEN_ENTRY: &str = "claude-oauth-";
/// Every setup token starts with this.
pub const TOKEN_HEAD: &str = "sk-ant-oat";

fn quiet(cmd: &mut Command) -> &mut Command {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}

/// rbw is installed and unlocked, so a `get` answers without a prompt.
pub fn rbw_unlocked() -> bool {
    which("rbw").is_some()
        && crate::status(quiet(Command::new("rbw").arg("unlocked"))).is_ok_and(|s| s.success())
}

/// `rbw get <entry>`: the first line holds the secret; `None` when rbw has no such entry.
pub fn rbw_get(entry: &str) -> Option<String> {
    stdout_of(
        Command::new("rbw")
            .args(["get", entry])
            .stderr(Stdio::null()),
    )
}

/// The account's token: `None` for "never set up". Unless `quiet`, one line on stderr when rbw is
/// locked (it would prompt, which an unattended start cannot answer); the session then starts with
/// no token, and the line names the fix.
pub fn acct_token(c: &Ctx, name: &str, quiet: bool) -> Option<String> {
    if !rbw_unlocked() {
        let t = std::fs::read_to_string(c.token_dir.join(name)).unwrap_or_default();
        let t = t.trim_end_matches('\n');
        if t.starts_with(TOKEN_HEAD) {
            return Some(t.to_string());
        }
        if !quiet && which("rbw").is_some() {
            eprintln!(
                "claude-acct: rbw is locked and this machine has no pushed copy, so {name} starts with no setup token: rbw unlock, or claude-acct token push here"
            );
        }
        return None;
    }
    rbw_get(&format!("{TOKEN_ENTRY}{name}")).filter(|t| t.starts_with(TOKEN_HEAD))
}

/// The token of the account a name or dir names; `None`, with the reason on stderr when there is
/// one to give, when it has none.
pub fn token_of(c: &Ctx, arg: &str) -> Option<String> {
    let Some(name) = c.acct_name(arg) else {
        eprintln!(
            "claude-acct token: no account '{arg}' in {}",
            c.accounts_file.display()
        );
        return None;
    };
    acct_token(c, &name, false)
}

/// `token [name|dir]`: the account's token on stdout, no newline; exit 1 and nothing when it has none.
pub fn token(c: &Ctx, arg: &str) -> i32 {
    match token_of(c, arg) {
        Some(t) => {
            print!("{t}");
            let _ = std::io::stdout().flush();
            0
        }
        None => 1,
    }
}

/// `token-prefix [dir]`: `CLAUDE_CODE_OAUTH_TOKEN="$(claude-acct token <dir>)" ` when that account
/// has a token now (from rbw, or the pushed copy where rbw is locked), else nothing: an account
/// without one starts signed out (check tokens trips on it). The pane's shell reads the token again
/// at launch, so it is never in a pane's command line.
pub fn token_prefix(c: &Ctx, arg: &str) -> i32 {
    print!("{}", token_prefix_text(c, arg));
    0
}

/// What `token_prefix` prints: the prefix, or nothing.
pub fn token_prefix_text(c: &Ctx, arg: &str) -> String {
    let Some(name) = c.acct_name(arg) else {
        return String::new();
    };
    if acct_token(c, &name, true).is_none() {
        return String::new();
    }
    let word = if arg.is_empty() { "-" } else { arg };
    format!(
        "CLAUDE_CODE_OAUTH_TOKEN=\"$(claude-acct token {})\" ",
        shell_quote(word)
    )
}

/// The token dir on the far host, expanded there.
const REMOTE_DIR: &str = "${XDG_CONFIG_HOME:-$HOME/.config}/claude-acct/tokens";

/// The one command `token push` runs on a host per account: write the copy from stdin, compare its
/// bytes with ours (`sum`, our `cksum`), then ask the host's own claude-acct for it, so a host whose
/// dotfiles predate the copy reads as failed.
fn push_cmd(n: &str, sum: &str) -> String {
    format!(
        "umask 077 && d={REMOTE_DIR} && mkdir -p \"$d\" && cat > \"$d/.{n}.tmp\" && mv -f \"$d/.{n}.tmp\" \"$d/{n}\" && [ \"$(cksum < \"$d/{n}\")\" = '{sum}' ] && PATH=$HOME/.local/bin:$PATH claude-acct token {n} >/dev/null 2>&1"
    )
}

/// `cmd` with `input` on its stdin; true when it ran and exited 0.
pub(crate) fn run_with_stdin(
    cmd: &mut Command,
    input: &[u8],
    stdout: Stdio,
) -> Option<(bool, Vec<u8>)> {
    let mut child = crate::spawn(cmd.stdin(Stdio::piped()).stdout(stdout)).ok()?;
    let mut pipe = child.stdin.take()?;
    let wrote = pipe.write_all(input).is_ok();
    drop(pipe);
    let out = child.wait_with_output().ok()?;
    Some((wrote && out.status.success(), out.stdout))
}

/// `cksum` of the bytes, as the far host's own `cksum` prints it.
fn cksum(t: &str) -> String {
    run_with_stdin(&mut Command::new("cksum"), t.as_bytes(), Stdio::piped())
        .map(|(_, out)| String::from_utf8_lossy(&out).trim_end().to_string())
        .unwrap_or_default()
}

/// This machine by any name `token push` may be handed: ssh to itself needs a host key nobody
/// accepted, so it runs the command here.
fn is_here(host: &str) -> bool {
    if matches!(host, "localhost" | "127.0.0.1") {
        return true;
    }
    ["-s", ""].iter().any(|flag| {
        let mut cmd = Command::new("hostname");
        if !flag.is_empty() {
            cmd.arg(flag);
        }
        crate::output(cmd.stderr(Stdio::null()))
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim_end_matches('\n') == host)
    })
}

/// `token push <host...>`: copy every account's token from this machine's unlocked rbw to each
/// host's token dir (0600), over ssh stdin: never an argument, never a pane. Exit 1 when any host
/// failed, 2 when rbw or cksum cannot be run here.
pub fn push(c: &Ctx, hosts: &[String]) -> i32 {
    if hosts.is_empty() {
        eprintln!("usage: claude-acct token push <host...>");
        return 2;
    }
    if !rbw_unlocked() {
        eprintln!("claude-acct token push: rbw is locked or missing here; rbw unlock, then re-run");
        return 2;
    }
    let mut fail = 0;
    let mut have = Vec::new();
    for (n, _) in c.accounts() {
        match rbw_get(&format!("{TOKEN_ENTRY}{n}")) {
            Some(t) if t.starts_with(TOKEN_HEAD) => {
                let sum = cksum(&t);
                if sum.is_empty() {
                    eprintln!("claude-acct token push: cksum did not run here, so no host's copy can be checked");
                    return 2;
                }
                have.push((n, t, sum));
            }
            _ => {
                eprintln!(
                    "claude-acct token push: {n} has no token in rbw: claude-acct setup-token {n}"
                );
                fail = 1;
            }
        }
    }
    for host in hosts {
        if host.starts_with('-') {
            eprintln!("claude-acct token push: '{host}' is not a host");
            fail = 1;
            continue;
        }
        if !push_host(host, &have) {
            fail = 1;
        }
    }
    fail
}

/// Every `(name, token, cksum)` in `have` to one host; the `<host>: <names> read back` line. False
/// when any failed.
fn push_host(host: &str, have: &[(String, String, String)]) -> bool {
    let here = is_here(host);
    let mut ok = Vec::new();
    for (n, t, sum) in have {
        let cmd = push_cmd(n, sum);
        let mut run = if here {
            let mut b = Command::new("bash");
            b.args(["-c", &cmd]);
            b
        } else {
            let mut s = Command::new("ssh");
            s.args([
                "-T",
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=10",
                host,
                &cmd,
            ]);
            s
        };
        if run_with_stdin(&mut run, t.as_bytes(), Stdio::inherit()).is_some_and(|(ok, _)| ok) {
            ok.push(n.as_str());
        } else {
            eprintln!(
                "claude-acct token push: {host}: {n} failed (ssh, a short write, or its claude-acct does not read the copy: pull its dotfiles)"
            );
        }
    }
    let read = if ok.is_empty() {
        "none".to_string()
    } else {
        ok.join(" ")
    };
    println!("{host}: {read} read back");
    ok.len() == have.len()
}

/// `check tokens`: exit 1 when a token is expired, near expiry or missing, 2 when rbw cannot be
/// read. The reader of the `expires:` notes is token-expiry (every rbw entry that carries one); this
/// adds the one Claude fact it cannot know, that every account in the accounts file must hold a
/// token: it is the account's only sign-in, so a session on it stops on "Not logged in". The
/// claude-acct-tokens Sentinel watch runs this hourly. A locked rbw says `unreadable:`, which the
/// watch reads as UNKNOWN, not a token trip (ar-3611).
pub fn check_tokens(c: &Ctx) -> i32 {
    let mut cmd = Command::new(c.local.join("bin/token-expiry"));
    for (n, _) in c.accounts() {
        cmd.arg("--require").arg(format!("{TOKEN_ENTRY}{n}"));
    }
    match crate::status(&mut cmd) {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("claude-acct check tokens: token-expiry: {e}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_cmd_is_the_one_line_the_far_host_runs() {
        assert_eq!(
            push_cmd("alt", "123 108"),
            // Two lines, so the ledger's headless-launch scan does not read the dir and mkdir's
            // flag as a claude call.
            [
                "umask 077 && d=${XDG_CONFIG_HOME:-$HOME/.config}/claude-acct/tokens",
                " && mkdir -p \"$d\" && cat > \"$d/.alt.tmp\" && mv -f \"$d/.alt.tmp\" \"$d/alt\" && [ \"$(cksum < \"$d/alt\")\" = '123 108' ] && PATH=$HOME/.local/bin:$PATH claude-acct token alt >/dev/null 2>&1",
            ]
            .concat()
        );
    }
}
