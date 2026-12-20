//! `setup-token [--renew] [name]`: mint, verify and store each account's setup token. The token
//! lives in memory and in the 0600 files of one 0700 scratch dir, removed on return or when the run
//! is interrupted; it is never an argument and never printed here.
//! The probe: claude -p "Reply with the word ok" --model haiku, on the new token, so a token that
//! cannot run a call is never stored (PIPELINES.md lists it under this file).

use super::accounts::{which, write_new, Ctx};
use super::token::{acct_token, rbw_get, rbw_unlocked, TOKEN_ENTRY, TOKEN_HEAD};
use crate::clock;
use agent_core::conf::shell_quote;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

/// `sk-ant-oat01-` and 95 more; a shorter scrape is a wrapped line, so setup-token asks for a paste.
const TOKEN_LEN: usize = 108; // mechanism: the token format's length
/// The usage endpoint refuses a setup token; setup-token records whether it still does.
const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
/// A minted token's life, as `claude setup-token` grants it; the `expires:` note token-expiry reads.
const TOKEN_DAYS: i64 = 365; // mechanism: the life claude setup-token grants

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: i32) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}

extern "C" {
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
}

/// SIGINT and SIGTERM, the same number on Linux and macOS.
const SIGINT: i32 = 2; // mechanism: the signal number
const SIGTERM: i32 = 15; // mechanism: the signal number

/// The scratch dir, removed however the run ends.
struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Tmp {
    fn new() -> std::io::Result<Tmp> {
        for n in 0..100 {
            let p =
                std::env::temp_dir().join(format!("claude-acct-setup.{}.{n}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&p) {
                Ok(()) => return Ok(Tmp(p)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(std::io::ErrorKind::AlreadyExists.into())
    }
    /// A child just ended: an interrupt the terminal sent it was ours too, so end the run.
    fn checkpoint(&self) {
        if INTERRUPTED.load(Ordering::SeqCst) {
            let _ = fs::remove_dir_all(&self.0);
            std::process::exit(130);
        }
    }
}

/// The last whole token (`TOKEN_LEN` long) in a terminal transcript: colour codes and carriage
/// returns dropped, then every `sk-ant-oat<digits>-<word>` run per line, as `grep -o` finds them.
pub fn scrape_token(screen: &[u8]) -> Option<String> {
    let mut clean = Vec::with_capacity(screen.len());
    let mut i = 0;
    while i < screen.len() {
        if screen[i] == 0x1b && screen.get(i + 1) == Some(&b'[') {
            let mut j = i + 2;
            while screen
                .get(j)
                .is_some_and(|c| c.is_ascii_digit() || *c == b';' || *c == b'?')
            {
                j += 1;
            }
            if screen.get(j).is_some_and(u8::is_ascii_alphabetic) {
                i = j + 1;
                continue;
            }
        }
        if screen[i] != b'\r' {
            clean.push(screen[i]);
        }
        i += 1;
    }
    let word = |c: &u8| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-';
    let head = TOKEN_HEAD.as_bytes();
    let mut last = None;
    let mut i = 0;
    while i + head.len() <= clean.len() {
        if !clean[i..].starts_with(head) {
            i += 1;
            continue;
        }
        let mut j = i + head.len();
        while clean.get(j).is_some_and(u8::is_ascii_digit) {
            j += 1;
        }
        let body = j + 1;
        if clean.get(j) != Some(&b'-') || !clean.get(body).is_some_and(word) {
            i += 1;
            continue;
        }
        let mut end = body;
        while clean.get(end).is_some_and(word) {
            end += 1;
        }
        if end - i == TOKEN_LEN {
            last = Some(String::from_utf8_lossy(&clean[i..end]).into_owned());
        }
        i = end;
    }
    last
}

/// The hidden paste: the terminal's own `read -s`, so nothing echoes.
fn read_hidden() -> String {
    print!("   token not read from the screen; paste it (hidden): ");
    let _ = std::io::stdout().flush();
    let t = crate::output(
        Command::new("bash")
            .args(["-c", "read -rs t; printf %s \"$t\""])
            .stdin(Stdio::inherit())
            .stderr(Stdio::inherit()),
    )
    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    .unwrap_or_default();
    println!();
    t
}

/// `claude setup-token` on a scratch config dir (minting a token must not touch the account's
/// login state), read off the screen when `script` can record it, else pasted.
fn mint(tmp: &Tmp) -> String {
    let cfg = tmp.0.join("cfg");
    let mut tok = None;
    if which("script").is_some() {
        // claude draws at the terminal's own width, so a token it wraps is cut short in the
        // capture: only a whole one is taken, else the hidden paste asks for it.
        let pty = tmp.0.join("pty.log");
        let inner = format!(
            "env CLAUDE_CONFIG_DIR={} claude setup-token",
            shell_quote(&cfg.to_string_lossy())
        );
        let _ = crate::status(Command::new("script").args(["-qf", "-c", &inner]).arg(&pty));
        tmp.checkpoint();
        tok = scrape_token(&fs::read(&pty).unwrap_or_default());
    } else {
        let _ = crate::status(
            Command::new("claude")
                .arg("setup-token")
                .env("CLAUDE_CONFIG_DIR", &cfg),
        );
        tmp.checkpoint();
    }
    match tok {
        Some(t) => t,
        None => {
            let t = read_hidden();
            tmp.checkpoint();
            t
        }
    }
}

/// One tiny call that must bill the subscription, on the new token alone.
fn probe(tmp: &Tmp, tok: &str) -> bool {
    let out = tmp.0.join("probe.out");
    let Ok(f) = fs::File::create(&out) else {
        return false;
    };
    let Ok(f2) = f.try_clone() else { return false };
    let ran = crate::status(
        Command::new("claude")
            .args([
                "-p",
                "Reply with the word ok",
                "--model",
                "haiku",
                "--max-turns",
                "1",
            ])
            .env_remove("ANTHROPIC_BASE_URL")
            .env("CLAUDE_CONFIG_DIR", tmp.0.join("cfg"))
            .env("CLAUDE_CODE_OAUTH_TOKEN", tok)
            .stdin(Stdio::null())
            .stdout(f)
            .stderr(f2),
    )
    .is_ok_and(|s| s.success());
    tmp.checkpoint();
    ran && has_word_ok(&fs::read(&out).unwrap_or_default())
}

/// `grep -qiw ok`: "ok" in any case, not inside a longer word.
fn has_word_ok(b: &[u8]) -> bool {
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    b.windows(2).enumerate().any(|(i, w)| {
        w.eq_ignore_ascii_case(b"ok")
            && (i == 0 || !word(b[i - 1]))
            && b.get(i + 2).is_none_or(|c| !word(*c))
    })
}

/// The usage endpoint's answer to the token: `accepted` or `rejected (HTTP <code>)`. The header
/// goes in on stdin (`-K -`): argv is readable by every process on the machine.
fn usage_note(tok: &str) -> String {
    let code = crate::spawn(
        Command::new("curl")
            .args([
                "-sS",
                "-m",
                "10",
                "-K",
                "-",
                "-o",
                "/dev/null",
                "-w",
                "%{http_code}",
                USAGE_URL,
            ])
            .args(["-H", "anthropic-beta: oauth-2025-04-20"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .ok()
    .and_then(|mut child| {
        let mut pipe = child.stdin.take()?;
        let _ = writeln!(pipe, "header = \"Authorization: Bearer {tok}\"");
        drop(pipe);
        let out = child.wait_with_output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    })
    .unwrap_or_else(|| "000".into());
    if code == "200" {
        "accepted".into()
    } else {
        format!("rejected (HTTP {code})")
    }
}

/// `rbw add` or `rbw edit` the entry with the text of `entry`: rbw opens $EDITOR on a temp file, and
/// ours copies the entry in, so the token is never an argument.
fn store(tmp: &Tmp, name: &str, entry: &str) -> Result<(), String> {
    let ent = tmp.0.join("entry");
    let ed = tmp.0.join("editor");
    write_new(&ent, entry.as_bytes(), 0o600).map_err(|e| format!("{}: {e}", ent.display()))?;
    let script = format!(
        "#!/bin/sh\ncat {} > \"$1\"\n",
        shell_quote(&ent.to_string_lossy())
    );
    write_new(&ed, script.as_bytes(), 0o700).map_err(|e| format!("{}: {e}", ed.display()))?;
    let _ = fs::set_permissions(&ed, fs::Permissions::from_mode(0o700));
    let rbw_name = format!("{TOKEN_ENTRY}{name}");
    let verb = if rbw_get(&rbw_name).is_some() {
        "edit"
    } else {
        "add"
    };
    let ok = crate::status(
        Command::new("rbw")
            .args([verb, &rbw_name])
            .env("EDITOR", &ed)
            .env("VISUAL", &ed),
    )
    .is_ok_and(|s| s.success());
    tmp.checkpoint();
    if ok {
        Ok(())
    } else {
        Err(format!("rbw {verb} failed"))
    }
}

/// Mint, verify and store one account's token. True when stored or already held; false with the
/// reason printed.
fn setup_one(c: &Ctx, name: &str, dir: &str, renew: bool) -> bool {
    let cfg_dir = if dir.is_empty() {
        c.home.clone()
    } else {
        PathBuf::from(dir)
    };
    let email = super::core::email_of(&cfg_dir.join(".claude.json"));
    let who = if email.is_empty() {
        format!("the account you use for {name} (its email is unknown here)")
    } else {
        email.clone()
    };
    println!("== {name}: sign in as {who} ==");
    if !renew && acct_token(c, name, true).is_some() {
        println!("   {name} already has a token (rbw {TOKEN_ENTRY}{name}); --renew replaces it");
        return true;
    }
    let tmp = match Tmp::new() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("   {name}: cannot make a scratch dir: {e}");
            return false;
        }
    };
    let that = if email.is_empty() {
        "that account"
    } else {
        &email
    };
    println!(
        "   claude setup-token opens a browser: sign in as {that}, approve, and the token prints."
    );
    let tok = mint(&tmp);
    if !tok.starts_with(TOKEN_HEAD) {
        eprintln!("   {name}: no token (it starts {TOKEN_HEAD}); nothing stored");
        return false;
    }
    match keep(&tmp, name, &email, &tok) {
        Ok(exp) => {
            drop(tmp);
            println!("   stored: rbw {TOKEN_ENTRY}{name}, expires {exp}");
            true
        }
        Err(e) => {
            eprintln!("   {name}: {e}");
            false
        }
    }
}

/// Verify a minted token with one call and store it in rbw with its notes; its expiry day, or why
/// nothing was stored.
fn keep(tmp: &Tmp, name: &str, email: &str, tok: &str) -> Result<String, String> {
    if ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"]
        .iter()
        .any(|v| super::accounts::env_set(v).is_some())
    {
        return Err("ANTHROPIC_API_KEY or ANTHROPIC_AUTH_TOKEN is set, so the call would not bill the subscription; unset it and re-run".into());
    }
    if !probe(tmp, tok) {
        return Err("the token did not run a call; nothing stored".into());
    }
    println!("   verified: one haiku call ran on the token");
    let note = usage_note(tok);
    tmp.checkpoint();
    println!("   usage endpoint: {note}");
    let now = clock::now();
    let exp = clock::local_day(now + TOKEN_DAYS * 86_400);
    let entry = format!(
        "{tok}\n\nemail: {}\nminted: {}\nexpires: {exp}\nusage_endpoint: {note}\n",
        if email.is_empty() { "unknown" } else { email },
        clock::local_day(now)
    );
    store(tmp, name, &entry)?;
    if rbw_get(&format!("{TOKEN_ENTRY}{name}")).as_deref() != Some(tok) {
        return Err(format!(
            "rbw does not hold the token it was given; check the vault entry {TOKEN_ENTRY}{name}"
        ));
    }
    Ok(exp)
}

/// Why this machine cannot mint a token now, if it cannot.
fn unready() -> Option<&'static str> {
    if which("rbw").is_none() {
        Some("rbw is not installed")
    } else if !rbw_unlocked() {
        Some("rbw is locked; run rbw unlock first")
    } else if which("claude").is_none() {
        Some("claude is not on PATH")
    } else {
        None
    }
}

/// `setup-token [--renew] [name]`.
pub fn setup_token(c: &Ctx, args: &[String]) -> i32 {
    let mut renew = false;
    let mut want = String::new();
    for a in args {
        match a.as_str() {
            "--renew" => renew = true,
            a if a.starts_with('-') => {
                eprintln!("usage: claude-acct setup-token [--renew] [name]");
                return 2;
            }
            a => want = a.to_string(),
        }
    }
    // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
    unsafe {
        signal(SIGINT, on_signal);
        signal(SIGTERM, on_signal);
    }
    if let Some(why) = unready() {
        eprintln!("claude-acct setup-token: {why}");
        return 1;
    }
    let name = if want.is_empty() {
        None
    } else {
        match c.acct_name(&want) {
            Some(n) => Some(n),
            None => {
                eprintln!(
                    "claude-acct setup-token: no account '{want}' in {}",
                    c.accounts_file.display()
                );
                return 1;
            }
        }
    };
    let mut fail = 0;
    // An interrupt outside a child (rbw's read-back, between accounts) ends the run here, once
    // setup_one has removed its scratch dir, before the next account opens a browser.
    let stop = || INTERRUPTED.load(Ordering::SeqCst);
    for (n, dir) in c.accounts() {
        if stop() {
            break;
        }
        if name.as_ref().is_some_and(|w| *w != n) {
            continue;
        }
        if !setup_one(c, &n, &dir, renew) {
            fail = 1;
        }
    }
    if stop() {
        130
    } else {
        fail
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tok(n: usize) -> String {
        format!("sk-ant-oat01-{}", "a".repeat(n - 13))
    }

    #[test]
    fn scrape_takes_the_last_whole_token_off_a_coloured_screen() {
        let whole = tok(TOKEN_LEN);
        let other = format!("sk-ant-oat01-{}", "b".repeat(TOKEN_LEN - 13));
        let screen = format!(
            "\x1b[2J\x1b[?25lYour token:\r\n\x1b[1m{}\x1b[0m\r\n{whole}\r\nthen {other}\n",
            &whole[..60]
        );
        assert_eq!(
            scrape_token(screen.as_bytes()).as_deref(),
            Some(other.as_str())
        );
        let wrapped = format!("{}\r\n{}\n", &whole[..80], &whole[80..]);
        assert_eq!(
            scrape_token(wrapped.as_bytes()),
            None,
            "a wrapped token is cut, so none"
        );
        assert_eq!(
            scrape_token(format!("{}x\n", tok(TOKEN_LEN)).as_bytes()),
            None
        );
        let split = format!("sk-ant-oat01-\x1b[0m{}", "a".repeat(TOKEN_LEN - 13));
        assert_eq!(
            scrape_token(split.as_bytes()).as_deref(),
            Some(whole.as_str()),
            "a colour code inside it is dropped first"
        );
        assert_eq!(scrape_token(b"sk-ant-oat-"), None);
    }

    #[test]
    fn the_probe_answer_is_the_whole_word_ok() {
        assert!(has_word_ok(b"OK"));
        assert!(has_word_ok(b"ok.\n"));
        assert!(has_word_ok(b"Sure, Ok"));
        assert!(!has_word_ok(b"token"));
        assert!(!has_word_ok(b"okay"));
        assert!(!has_word_ok(b""));
    }
}
