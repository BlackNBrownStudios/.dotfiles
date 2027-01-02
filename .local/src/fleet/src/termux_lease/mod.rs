//! termux-lease: see and move the fleet lease from the phone, through a fleet machine. phone-bins builds it for
//! the phone (`.config/phone-bins/bins`); a fleet host has no use for it, so `.local/bin` links none.
//!
//! The phone has no store, so every answer comes from `fleet-lease` on a fleet machine over ssh: the first host on
//! the phone's list that answers (one ssh destination a line, `#` comments; phone-setup writes it, since it needs
//! the list before any binary is here). A host ssh cannot reach (exit 255) is skipped. Nothing here decides where
//! the lease goes: `fleet-lease pin` does, with its own refusals. Usage: `usage.txt`; the phone: docs/phone.md.
//!
//! - TERMUX_LEASE_HOSTS_FILE  the host list (default ~/.config/termux-lease/hosts)
//! - TERMUX_SHORTCUTS_DIR     where install writes the shortcuts (default ~/.shortcuts, what Termux:Widget reads)

#[cfg(test)]
mod tests;

use fleet_base::rc_of;
use fleet_base::var_or;
use fleet_base::{output, var};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const LEASE_USAGE: &str = include_str!("usage.txt");
/// A host that does not answer in 6 s is skipped, so a sleeping laptop costs seconds. A connection that goes dead
/// later (the phone changes network, the laptop sleeps) is dropped after two missed keepalives, and ssh exits 255.
/// phone-bins and phone-setup are the other phone tools; only this one sshes, and it passes these options.
const SSH_OPTS: [&str; 10] = [
    "-o",
    "ConnectTimeout=6",
    "-o",
    "ServerAliveInterval=6",
    "-o",
    "ServerAliveCountMax=2",
    "-o",
    "BatchMode=yes",
    "-o",
    "StrictHostKeyChecking=accept-new",
];
/// ssh's exit when it reached no host.
const SSH_UNREACHED: i32 = 255; // mechanism: ssh(1)'s own error exit
/// Non-interactive ssh does not read the login profile, so ~/.local/bin may be missing from PATH there. The remote
/// run is capped at 120 s (exit 124), so a fleet-lease stuck on a store remote cannot hang the shortcut. A pin cut
/// off there has written origin or not; the holders' next renew acts on what it reads.
const REMOTE: &str = r#"PATH="$HOME/.local/bin:$PATH" timeout 120 fleet-lease"#;
/// The shortcuts install writes, each running this binary with its own name's verb.
const SHORTCUTS: [&str; 2] = ["status", "pin"];
const TERMUX_BASH: &str = "/data/data/com.termux/files/usr/bin/bash";

/// The CLI: `status`, `pin` or `install`; anything else prints the usage and exits 2.
pub fn run(args: &[String]) -> i32 {
    let mut out = std::io::stdout();
    match args {
        [v] if v == "status" => with_hosts(|h| status(h, &mut out)),
        [v] if v == "pin" => with_hosts(|h| pin(h, &mut Terminal, &mut out)),
        [v] if v == "install" => install(&mut out),
        _ => {
            eprint!("{LEASE_USAGE}");
            2
        }
    }
}

fn fail(msg: &str) -> i32 {
    fleet_base::die("termux-lease", 1, msg)
}

fn hosts_file() -> PathBuf {
    PathBuf::from(var_or(
        "TERMUX_LEASE_HOSTS_FILE",
        &format!("{}/.config/termux-lease/hosts", var("HOME")),
    ))
}

/// The hosts in FILE, in order: the first word of each line that is neither blank nor a `#` comment.
fn hosts(file: &Path) -> std::io::Result<Vec<String>> {
    Ok(std::fs::read_to_string(file)?
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .collect())
}

/// Runs VERB with the host list, or says how to make one.
fn with_hosts(verb: impl FnOnce(&[String]) -> i32) -> i32 {
    let file = hosts_file();
    match hosts(&file) {
        Ok(h) => verb(&h),
        Err(_) => fail(&format!(
            "no host list at {}: run phone-setup and choose the lease shortcuts",
            file.display()
        )),
    }
}

/// The host that answered a remote call, with the call's exit and stdout. Its stderr has gone to the terminal.
struct Reached {
    host: String,
    rc: i32,
    out: String,
}

/// Runs `fleet-lease ARGS` on HOST; ssh's 255 when it could not run ssh at all.
fn remote(host: &str, args: &str) -> (i32, String, String) {
    match output(
        Command::new("ssh")
            .args(SSH_OPTS)
            .arg(host)
            .arg(format!("{REMOTE} {args}")),
    ) {
        Ok(o) => (
            rc_of(o.status),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        Err(e) => (SSH_UNREACHED, String::new(), format!("ssh: {e}\n")),
    }
}

/// `fleet-lease ARGS` on the first of HOSTS that answers; Err names the hosts tried when none did.
fn reach(hosts: &[String], args: &str) -> Result<Reached, String> {
    let mut tried = Vec::new();
    for h in hosts {
        eprintln!("asking {h} ...");
        let (rc, out, err) = remote(h, args);
        if rc == SSH_UNREACHED {
            tried.push(h.as_str());
            continue;
        }
        eprint!("{err}");
        return Ok(Reached {
            host: h.clone(),
            rc,
            out,
        });
    }
    let tried = if tried.is_empty() {
        format!("none listed in {}", hosts_file().display())
    } else {
        tried.join(" ")
    };
    Err(format!(
        "no host answered ({tried}): is the tailnet up on the phone?"
    ))
}

/// `termux-lease status`: who holds the fleet lease, and which host said so; fleet-lease's exit.
fn status(hosts: &[String], out: &mut dyn Write) -> i32 {
    match reach(hosts, "status") {
        Ok(r) => {
            let _ = writeln!(out, "via {}:\n{}", r.host, r.out.trim_end_matches('\n'));
            r.rc
        }
        Err(e) => fail(&e),
    }
}

/// One answer typed at a prompt, trimmed as bash's `read -r` reads it; None at end of input.
pub(crate) fn ask(input: &mut dyn BufRead, out: &mut dyn Write, prompt: &str) -> Option<String> {
    let _ = write!(out, "{prompt}");
    let _ = out.flush();
    let mut line = String::new();
    match input.read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim().to_string()),
    }
}

/// What answers `pin`'s prompts: the terminal, or a test's typed lines.
trait Answers {
    /// One typed answer, as `ask` reads it.
    fn line(&mut self, out: &mut dyn Write, prompt: &str) -> Option<String>;
    /// A y/N; no answer is no.
    fn yes(&mut self, question: &str) -> bool;
}

/// Stdin, locked per prompt: `tty::yes` takes the lock itself, so one held across `pin` would hang it.
struct Terminal;

impl Answers for Terminal {
    fn line(&mut self, out: &mut dyn Write, prompt: &str) -> Option<String> {
        ask(&mut std::io::stdin().lock(), out, prompt)
    }

    fn yes(&mut self, question: &str) -> bool {
        fleet_base::tty::yes(question)
    }
}

/// The names fleet-lease pin itself accepts; anything else would reach a remote shell.
fn host_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && b.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}

/// `termux-lease pin`: pick a home from `fleet-lease homes` (or type a host), confirm, and run `fleet-lease pin`
/// on the host that listed the homes; then the new status. The human's emergency switch (docs/phone.md).
fn pin(hosts: &[String], answers: &mut dyn Answers, out: &mut dyn Write) -> i32 {
    let listed = match reach(hosts, "homes") {
        Ok(r) if r.rc == 0 => r,
        Ok(r) => return fail(&format!("fleet-lease homes failed on {}", r.host)),
        Err(e) => return fail(&e),
    };
    let homes: Vec<&str> = listed
        .out
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    if let Ok(now) = reach(std::slice::from_ref(&listed.host), "status") {
        if now.rc == 0 {
            let _ = writeln!(
                out,
                "now, via {}:\n{}\n",
                now.host,
                now.out.trim_end_matches('\n')
            );
        }
    }
    let _ = writeln!(out, "Pin the fleet lease to:");
    for (i, h) in homes.iter().enumerate() {
        let _ = writeln!(out, "  {}) {h}", i + 1);
    }
    let _ = writeln!(out, "  o) another host (type its name)\n  q) quit");
    let Some(choice) = answers.line(out, "> ") else {
        return 1;
    };
    let to = match choice.as_str() {
        "q" | "Q" | "" => return nothing(out),
        "o" | "O" => match answers.line(out, "host: ") {
            Some(t) => t,
            None => return 1,
        },
        n => match n.parse::<usize>() {
            Ok(i) if (1..=homes.len()).contains(&i) => homes[i - 1].to_string(),
            _ => return fail(&format!("no choice {n}")),
        },
    };
    if !host_name(&to) {
        return fail(&format!("not a host name: {to}"));
    }
    let via = &listed.host;
    if !answers.yes(&format!("Pin the fleet lease to {to} (run on {via})?")) {
        return nothing(out);
    }
    let (rc, said, err) = remote(via, &format!("pin {to}"));
    let _ = write!(out, "{said}");
    eprint!("{err}");
    if rc != 0 {
        return fail(&format!("fleet-lease pin {to} exited {rc} on {via}"));
    }
    status(hosts, out)
}

fn nothing(out: &mut dyn Write) -> i32 {
    let _ = writeln!(out, "nothing pinned");
    0
}

/// `termux-lease install`: the Termux:Widget shortcuts lease-status and lease-pin, each running this binary, so
/// a `phone-bins` fetch updates what they do; then the hosts they will ask.
fn install(out: &mut dyn Write) -> i32 {
    let exe = match fleet_base::checkout::own_exe() {
        Ok(p) => p,
        Err(e) => return fail(&format!("cannot find this binary: {e}")),
    };
    let dir = PathBuf::from(var_or(
        "TERMUX_SHORTCUTS_DIR",
        &format!("{}/.shortcuts", var("HOME")),
    ));
    if let Err(e) = write_shortcuts(&dir, &exe, out) {
        return fail(&format!(
            "cannot write the shortcuts in {}: {e}",
            dir.display()
        ));
    }
    with_hosts(|h| {
        let _ = writeln!(out, "they ask, first that answers: {}", h.join(" "));
        0
    })
}

fn write_shortcuts(dir: &Path, exe: &Path, out: &mut dyn Write) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    for verb in SHORTCUTS {
        let file = dir.join(format!("lease-{verb}"));
        std::fs::write(
            &file,
            format!("#!{TERMUX_BASH}\nexec \"{}\" {verb}\n", exe.display()),
        )?;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))?;
        let _ = writeln!(out, "wrote {}", file.display());
    }
    Ok(())
}
