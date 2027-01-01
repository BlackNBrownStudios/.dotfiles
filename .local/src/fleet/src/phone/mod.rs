//! The phone's Rust: `phone-bins` on a fleet host builds the phone's binaries and streams them as a tar; `phone-setup`
//! on the phone asks the setup questions. The phone has no Rust toolchain and nothing is published (ask YkJmXd,
//! phone-only), so the host builds for it and the phone runs one line (docs/phone.md):
//! `ssh <host> '~/.local/bin/phone-bins' | tar -x -C ~/.local/bin`.
//!
//! The host builds a static `aarch64-unknown-linux-musl` binary in its own clone (rust-lld and Rust's bundled musl link
//! it, so no C cross toolchain; rustup adds the target on first use). Cargo's output goes to stderr, the tar to stdout,
//! so nothing but the archive reaches the pipe. Usage: `usage.txt`.
//!
//! - DOTFILES_DIR   the host's clone (default ~/.dotfiles)
//! - PHONE_BINS_FILE  the bins, "<crate dir under .local/src> <bin>" a line (default the clone's .config/phone-bins/bins)

mod setup;
#[cfg(test)]
mod tests;

use crate::{rc_of, var_or};
use fleet_base::var;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use setup::run_setup;

const PHONE_BINS_USAGE: &str = include_str!("usage.txt");
/// A static musl binary, which Android runs.
const TARGET: &str = "aarch64-unknown-linux-musl";
/// The names reach a cargo command line and a tar member list, so only these characters pass.
fn name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

/// One line of the bins file: the crate dir under `.local/src` and the bin it builds.
#[derive(Debug, PartialEq)]
struct Bin {
    crate_dir: String,
    name: String,
}

/// The bins in TEXT, in order; Err names the first line that is not `<crate> <bin>`.
fn parse_bins(text: &str) -> Result<Vec<Bin>, String> {
    let mut out = Vec::new();
    for l in text
        .lines()
        .filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty())
    {
        let mut w = l.split_whitespace();
        match (w.next(), w.next(), w.next()) {
            (Some(c), Some(b), None) if name_ok(c) && name_ok(b) => out.push(Bin {
                crate_dir: c.to_string(),
                name: b.to_string(),
            }),
            _ => return Err(format!("not a crate and bin: {l}")),
        }
    }
    Ok(out)
}

/// The bins to build: WANTED (each must be listed), else every listed one.
fn pick<'a>(all: &'a [Bin], wanted: &[String]) -> Result<Vec<&'a Bin>, String> {
    if wanted.is_empty() {
        return Ok(all.iter().collect());
    }
    wanted
        .iter()
        .map(|w| {
            all.iter()
                .find(|b| &b.name == w)
                .ok_or_else(|| format!("not in the bins file: {w}"))
        })
        .collect()
}

fn fail(msg: &str) -> i32 {
    eprintln!("phone-bins: {msg}");
    1
}

fn clone_dir() -> PathBuf {
    PathBuf::from(var_or(
        "DOTFILES_DIR",
        &format!("{}/.dotfiles", var("HOME")),
    ))
}

/// `PATH` for the build: a non-interactive ssh run has no login profile, so rustup's bin dir may be missing.
fn build_path() -> String {
    format!("{}/.cargo/bin:{}", var("HOME"), var("PATH"))
}

/// cargo's and rustup's output must not reach stdout, which carries the tar.
fn to_stderr() -> std::io::Result<Stdio> {
    Ok(Stdio::from(std::io::stderr().as_fd().try_clone_to_owned()?))
}

fn build(src: &Path, b: &Bin) -> Result<(), String> {
    let path = build_path();
    let run = |mut c: Command, what: &str| -> Result<(), String> {
        let out = to_stderr().map_err(|e| e.to_string())?;
        let st = c
            .env("PATH", &path)
            .stdin(Stdio::null())
            .stdout(out)
            .status()
            .map_err(|e| format!("{what}: {e}"))?;
        match rc_of(st) {
            0 => Ok(()),
            rc => Err(format!("{what} exited {rc}")),
        }
    };
    let mut add = Command::new("rustup");
    add.args(["target", "add", TARGET]);
    run(add, "rustup target add")?;
    let mut cargo = Command::new("cargo");
    cargo
        .current_dir(src.join(&b.crate_dir))
        .env("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER", "rust-lld")
        .args([
            "build",
            "--release",
            "--locked",
            "--target",
            TARGET,
            "--bin",
            &b.name,
        ]);
    run(cargo, &format!("building {}", b.name))
}

/// `phone-bins [<bin>...]`: build each bin for the phone and write them as a tar on stdout.
pub fn run_bins(args: &[String]) -> i32 {
    if args.iter().any(|a| a.starts_with('-')) {
        eprint!("{PHONE_BINS_USAGE}");
        return 2;
    }
    let clone = clone_dir();
    let file = PathBuf::from(var_or(
        "PHONE_BINS_FILE",
        &clone.join(".config/phone-bins/bins").to_string_lossy(),
    ));
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) => return fail(&format!("no bin list at {}: {e}", file.display())),
    };
    let all = match parse_bins(&text) {
        Ok(a) => a,
        Err(e) => return fail(&format!("{e} in {}", file.display())),
    };
    let chosen = match pick(&all, args) {
        Ok(c) => c,
        Err(e) => return fail(&e),
    };
    let src = clone.join(".local/src");
    for b in &chosen {
        if let Err(e) = build(&src, b) {
            return fail(&e);
        }
    }
    // The crate is a member of the .local/src workspace, whose target dir is its parent's.
    let mut tar = Command::new("tar");
    tar.arg("-c")
        .arg("-C")
        .arg(src.join("target").join(TARGET).join("release"))
        .args(chosen.iter().map(|b| b.name.as_str()));
    match tar.status() {
        Ok(st) if rc_of(st) == 0 => 0,
        Ok(st) => fail(&format!("tar exited {}", rc_of(st))),
        Err(e) => fail(&format!("tar: {e}")),
    }
}
