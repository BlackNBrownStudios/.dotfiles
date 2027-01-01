//! `phone-setup`: the questions that put an Android phone on the fleet, asked in Termux. It runs from `~/.local/bin`
//! after `phone-bins` put it there. Each optional piece is a y/N; an answer of end of input takes the default.
//!
//! 1. Termux packages (`pkg upgrade`, then git curl openssh cronie termux-services); a fresh Termux's curl can fail to
//!    load until the base is upgraded, so this runs first.
//! 2. The fleet check-in (printed: the workstation's `agent-core fleet-pulse enroll` writes the phone's config).
//! 3. sshd on port 8022, key-based, started by Termux:Boot.
//! 4. Notes on the phone, the terminal profile, and the lease shortcuts, each delegated to its own tool.
//!
//! - TERMUX_LEASE_HOSTS_FILE  the host list termux-lease reads (default ~/.config/termux-lease/hosts)
//! - TERMUX_LEASE_HOSTS       the hosts to write, space separated, instead of asking
//! - FLEET_GROUP              the check-in group (default android)
//! - DOTFILES_RAW_BASE        where the notes bootstrap scripts are fetched from when none is on PATH

use crate::termux_lease::ask;
use crate::{rc_of, var_or};
use fleet_base::var;
use std::io::{BufRead, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const RAW_BASE: &str = "https://raw.githubusercontent.com/BlackNBrownStudios/.dotfiles/main";
const PACKAGES: [&str; 5] = ["git", "curl", "openssh", "cronie", "termux-services"];
/// Termux:Boot runs this at boot. sshd needs no network to start, so it starts at once.
/// What an earlier phone-setup called its Termux:Boot script.
const OLD_BOOT: &str = "start-sshd.sh";
const BOOT_SSHD: &str = "#!/data/data/com.termux/files/usr/bin/bash\nsshd\n";

/// `y` or `n` typed at a prompt; DEFAULT for an empty line or end of input.
pub(super) fn yes(answer: Option<&str>, default: bool) -> bool {
    match answer.map(str::trim) {
        Some(a) if a.starts_with(['y', 'Y']) => true,
        Some(a) if a.starts_with(['n', 'N']) => false,
        _ => default,
    }
}

/// Appends KEY to FILE unless a line is already exactly it; true when it was added. The file is 0600.
pub(super) fn authorize(file: &Path, key: &str) -> std::io::Result<bool> {
    let have = agent_core::files::read_or_empty(file)?;
    if have.lines().any(|l| l == key) {
        return Ok(false);
    }
    let sep = if have.is_empty() || have.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
    std::fs::write(file, format!("{have}{sep}{key}\n"))?;
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))?;
    Ok(true)
}

/// Writes the host list, one destination a line, and returns what it holds.
pub(super) fn write_hosts(file: &Path, words: &[&str]) -> std::io::Result<String> {
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
    let text = words.join("\n") + "\n";
    std::fs::write(file, &text)?;
    Ok(text)
}

fn on_path(cmd: &str) -> Option<PathBuf> {
    std::env::split_paths(&var("PATH"))
        .map(|d| d.join(cmd))
        .find(|p| p.is_file())
}

fn say(out: &mut dyn Write, msg: &str) {
    let _ = writeln!(out, "==> {msg}");
}

fn ok(out: &mut dyn Write, msg: &str) {
    let _ = writeln!(out, "  ok {msg}");
}

/// Runs CMD with ARGS, output to the terminal; true when it exits 0.
fn run(cmd: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> bool {
    Command::new(cmd)
        .args(args)
        .status()
        .is_ok_and(|s| rc_of(s) == 0)
}

fn packages(out: &mut dyn Write) -> Result<(), String> {
    if on_path("pkg").is_none() {
        return Err("not Termux (no 'pkg'): run this inside the Termux app".into());
    }
    say(
        out,
        "updating Termux base packages (fixes the fresh-install libcurl mismatch)",
    );
    // A failed update or upgrade is not fatal: the install below says whether the packages are there.
    let _ = run("pkg", &["update", "-y"]);
    let _ = run("pkg", &["upgrade", "-y"]);
    say(out, &format!("installing {}", PACKAGES.join(" ")));
    let mut args = vec!["install", "-y"];
    args.extend(PACKAGES);
    if !run("pkg", &args) {
        return Err(
            "pkg install failed (for a mirror error run termux-change-repo, pick one, re-run)"
                .into(),
        );
    }
    if !run("curl", &["--version"]) {
        return Err(
            "curl cannot load after the upgrade: run 'pkg upgrade -y' by hand, then re-run".into(),
        );
    }
    ok(out, "packages ready");
    Ok(())
}

fn checkin(out: &mut dyn Write) {
    let group = var_or("FLEET_GROUP", "android");
    say(out, "fleet check-in:");
    let _ = writeln!(
        out,
        "  on the workstation run: agent-core fleet-pulse enroll --os termux --name <phone> --group {group} --out phone-curl.conf\n  \
         copy phone-curl.conf to ~/.config/fleet-pulse/curl.conf here (chmod 600), then paste the lines it printed."
    );
}

fn sshd(input: &mut dyn BufRead, out: &mut dyn Write) {
    let home = PathBuf::from(var("HOME"));
    say(
        out,
        "configuring Termux sshd (port 8022, key-based over the tailnet)",
    );
    let ssh = home.join(".ssh");
    let _ = std::fs::create_dir_all(&ssh);
    let _ = std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o700));
    let key = ask(
        input,
        out,
        "paste your DESKTOP public key (contents of ~/.ssh/id_ed25519.pub), or blank to skip: ",
    )
    .unwrap_or_default();
    if key.is_empty() {
        say(
            out,
            "no key pasted: set a password with `passwd` (key auth is preferred)",
        );
    } else {
        match authorize(&ssh.join("authorized_keys"), &key) {
            Ok(_) => ok(out, "authorized_keys updated (key auth)"),
            Err(e) => say(out, &format!("cannot write authorized_keys: {e}")),
        }
    }
    let boot_dir = home.join(".termux/boot");
    let boot = boot_dir.join("sshd");
    // lossy: the file of an older phone-setup, which slept before sshd; a leftover one only makes a second sshd fail.
    let _ = std::fs::remove_file(boot_dir.join(OLD_BOOT));
    let wrote = std::fs::create_dir_all(boot.parent().unwrap_or(Path::new(".")))
        .and_then(|()| std::fs::write(&boot, BOOT_SSHD))
        .and_then(|()| std::fs::set_permissions(&boot, std::fs::Permissions::from_mode(0o755)));
    if let Err(e) = wrote {
        say(out, &format!("cannot write {}: {e}", boot.display()));
    }
    let _ = run("sshd", &[]);
    ok(out, "sshd up on :8022 (and at boot via Termux:Boot)");
    let ip = Command::new("tailscale")
        .args(["ip", "-4"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.lines().next().map(str::to_string))
        .unwrap_or_else(|| "<phone-tailnet-ip>".into());
    let _ = writeln!(out, "  connect from a fleet machine:  ssh -p 8022 {ip}");
}

fn notes(out: &mut dyn Write) {
    let hint = "notes bootstrap needs your SSH key / repo URL: re-run notes-termux-bootstrap later";
    let bin = PathBuf::from(var("HOME")).join(".local/bin");
    let script = match on_path("notes-termux-bootstrap") {
        Some(p) => p,
        None => {
            say(out, "fetching notes-bootstrap + notes-termux-bootstrap");
            let base = var_or("DOTFILES_RAW_BASE", RAW_BASE);
            for name in ["notes-bootstrap", "notes-termux-bootstrap"] {
                let to = bin.join(name);
                let url = format!("{base}/.local/bin/{name}");
                if !run("curl", &["-fsSL", "-o", &to.to_string_lossy(), &url]) {
                    say(out, &format!("could not fetch {url}"));
                    return;
                }
                let _ = std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755));
            }
            bin.join("notes-termux-bootstrap")
        }
    };
    if !run(script, &[]) {
        say(out, hint);
    }
}

fn style(out: &mut dyn Write) {
    // No curl fallback: termux-style copies from the clone, so `git pull` plus a re-run is the one update path.
    let style = PathBuf::from(var("HOME")).join(".dotfiles/.local/bin/termux-style");
    if style.is_file() {
        if !run(style, &[]) {
            say(out, "termux-style failed: see above");
        }
    } else {
        say(
            out,
            "needs the dotfiles clone: git clone --depth 1 https://github.com/BlackNBrownStudios/.dotfiles ~/.dotfiles && ~/.dotfiles/.local/bin/termux-style",
        );
    }
}

fn lease(input: &mut dyn BufRead, out: &mut dyn Write) {
    let file = PathBuf::from(var_or(
        "TERMUX_LEASE_HOSTS_FILE",
        &format!("{}/.config/termux-lease/hosts", var("HOME")),
    ));
    let exe = PathBuf::from(var("HOME")).join(".local/bin/termux-lease");
    if !exe.is_file() {
        say(
            out,
            "no termux-lease here yet: run the phone-bins line in docs/phone.md, then re-run",
        );
        return;
    }
    if !file.is_file() {
        let typed = match var_or("TERMUX_LEASE_HOSTS", "") {
            t if !t.is_empty() => t,
            _ => ask(
                input,
                out,
                "ssh destinations to ask, first that answers wins (workstation, then razer): ",
            )
            .unwrap_or_default(),
        };
        let words: Vec<&str> = typed.split_whitespace().collect();
        if words.is_empty() {
            say(
                out,
                &format!(
                    "no host list at {}: re-run and name the hosts",
                    file.display()
                ),
            );
            return;
        }
        match write_hosts(&file, &words) {
            Ok(t) => ok(
                out,
                &format!("wrote {}: {}", file.display(), t.replace('\n', " ")),
            ),
            Err(e) => return say(out, &format!("cannot write {}: {e}", file.display())),
        }
    }
    if !run(&exe, &["--version"]) {
        say(
            out,
            "the termux-lease built for the phone did not run here: re-run phone-bins",
        );
    } else if !run(&exe, &["install"]) {
        say(out, "termux-lease install failed: see above");
    }
}

fn section(
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    prompt: &str,
    default: bool,
    skip: &str,
    go: impl FnOnce(&mut dyn BufRead, &mut dyn Write),
) {
    let _ = writeln!(out);
    let a = ask(input, out, prompt);
    if yes(a.as_deref(), default) {
        go(input, out);
    } else {
        say(out, skip);
    }
}

/// `phone-setup`: no arguments.
pub fn run_setup(args: &[String]) -> i32 {
    if !args.is_empty() {
        eprintln!("usage: phone-setup   (from Termux, after phone-bins; see docs/phone.md)");
        return 2;
    }
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut out = std::io::stdout();
    if let Err(e) = packages(&mut out) {
        eprintln!("phone-setup: {e}");
        return 1;
    }
    checkin(&mut out);
    section(
        &mut input,
        &mut out,
        "Set up SSH into this phone over the tailnet? [Y/n]: ",
        true,
        "skipping sshd",
        sshd,
    );
    section(
        &mut input,
        &mut out,
        "Set up notes-on-phone (notes CLI + sync + widget)? [y/N]: ",
        false,
        "skipping notes",
        |_, o| notes(o),
    );
    section(
        &mut input,
        &mut out,
        "Apply the Termux terminal profile (theme + row-saving layout)? [y/N]: ",
        false,
        "skipping terminal profile",
        |_, o| style(o),
    );
    section(
        &mut input,
        &mut out,
        "Add the fleet lease shortcuts (lease-status, lease-pin)? [y/N]: ",
        false,
        "skipping lease shortcuts",
        lease,
    );
    let _ = writeln!(out, "\nDone. Termux:Boot keeps this phone wired across reboots. It is on the board only once the fleet check-in above is pasted.");
    0
}
