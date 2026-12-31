//! `fleet-agent up|down|status|shell`: run the fleet-agent image on this box, a fleet worker anywhere docker runs.
//!
//! - `up`: pull the image and start the container (restarts with docker after a reboot)
//! - `down`: stop and remove the container; the volumes, and so every login, stay
//! - `status`: the container, its image, what is left to sign in (fleet-node signin), and whether its user units
//!   run (systemd is its PID 1, so a lease peer can run in it)
//! - `shell`: a login shell in it, for the sign-ins fleet-node signin lists (gh auth login, the overlay); each
//!   Claude account's token arrives by claude-acct token push <host> from a machine with rbw
//!
//! Env: FLEET_AGENT_IMAGE, FLEET_AGENT_PORT (2223), FLEET_AGENT_CPUS (a cpuset, so nproc inside reads it),
//! FLEET_AGENT_MEM, FLEET_AGENT_KEYS (the authorized_keys file sshd reads, ~/.ssh's by default; only that file
//! goes in, never a private key). FLEET_AGENT_NAME exists for the smoke test. Volumes and the sign-in walk:
//! containers/fleet-agent/README.md.

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

const TOOL: &str = "fleet-agent";
const USAGE: &str = "usage: fleet-agent up|down|status|shell";
/// The image's one user, whose home is a volume.
const USER: &str = "kblack0610"; // mechanism: the user the image is built with
const IMAGE: &str = "ghcr.io/kblack0610/fleet-agent:latest";
const PORT: &str = "2223"; // mechanism: the host port its sshd answers on, beside the box's own 22
/// The user manager's runtime dir, as a login sets it, so systemctl --user reaches the lingering manager.
const RUNTIME: &str = "XDG_RUNTIME_DIR=/run/user/1000"; // mechanism: the image user's uid
/// The label that holds what the container was started with.
const SPEC_LABEL: &str = "fleet-agent.spec";

/// What `up` starts the container with.
struct Cfg {
    name: String,
    image: String,
    port: String,
    cores: i64,
    cpus: String,
    mem: String,
    keys: String,
}

impl Cfg {
    fn from_env() -> Cfg {
        let cores = fleet_base::output(Command::new("nproc").stdin(Stdio::null()))
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
            .unwrap_or(1);
        Cfg {
            name: fleet_base::var_or("FLEET_AGENT_NAME", TOOL),
            image: fleet_base::var_or("FLEET_AGENT_IMAGE", IMAGE),
            port: fleet_base::var_or("FLEET_AGENT_PORT", PORT),
            cores,
            cpus: fleet_base::env_set("FLEET_AGENT_CPUS")
                .unwrap_or_else(|| default_cpus(cores).to_string()),
            mem: fleet_base::env_set("FLEET_AGENT_MEM").unwrap_or_else(default_mem),
            keys: fleet_base::env_set("FLEET_AGENT_KEYS").unwrap_or_else(|| {
                agent_core::session::home()
                    .join(".ssh/authorized_keys")
                    .display()
                    .to_string()
            }),
        }
    }
}

/// Two cores left to the box past four, all of a small one.
fn default_cpus(cores: i64) -> i64 {
    if cores > 4 {
        cores - 2
    } else {
        cores
    }
}

/// Three quarters of the box's memory, in docker's `<n>m`.
fn default_mem() -> String {
    let kb = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|m| {
            m.lines()
                .find_map(|l| l.strip_prefix("MemTotal:"))
                .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
        })
        .unwrap_or(0);
    format!("{}m", kb * 3 / 4 / 1024)
}

fn docker(args: &[&str]) -> Command {
    let mut c = Command::new("docker");
    c.args(args).stdin(Stdio::null());
    c
}

/// A docker call's exit, its output dropped.
fn quiet(args: &[&str]) -> i32 {
    fleet_base::status(docker(args).stdout(Stdio::null()).stderr(Stdio::null()))
        .map(fleet_base::rc_of)
        .unwrap_or(127)
}

/// A docker call's stdout, its trailing newline cut; None when it fails.
fn read(args: &[&str]) -> Option<String> {
    let o = fleet_base::output(docker(args).stderr(Stdio::null())).ok()?;
    o.status.success().then(|| {
        String::from_utf8_lossy(&o.stdout)
            .trim_end_matches('\n')
            .to_string()
    })
}

/// The core count to pin, once FLEET_AGENT_CPUS fits this box and the keys file holds a key; Err is the exit.
fn settings(c: &Cfg) -> Result<i64, i32> {
    let cpus = c
        .cpus
        .parse::<i64>()
        .ok()
        .filter(|n| (1..=c.cores).contains(n));
    let Some(cpus) = cpus else {
        eprintln!(
            "{TOOL}: FLEET_AGENT_CPUS={}, this box has {}",
            c.cpus, c.cores
        );
        return Err(2);
    };
    if std::fs::metadata(&c.keys).map_or(true, |m| m.len() == 0) {
        eprintln!(
            "{TOOL}: {} is missing or empty, so no one could ssh in",
            c.keys
        );
        return Err(2);
    }
    Ok(cpus)
}

/// Pulls the image, or falls back to a local copy; Err is the exit when there is neither.
fn pull(c: &Cfg) -> Result<(), i32> {
    // A box offline, or an image only built here (the smoke's), runs the local copy, and says so.
    let pull = fleet_base::output(docker(&["pull", "-q", &c.image]).stdout(Stdio::null()));
    if !pull.as_ref().is_ok_and(|o| o.status.success()) {
        let err = pull.map_or_else(
            |e| e.to_string(),
            |o| {
                String::from_utf8_lossy(&o.stderr)
                    .trim_end_matches('\n')
                    .to_string()
            },
        );
        if quiet(&["image", "inspect", &c.image]) != 0 {
            eprintln!(
                "{TOOL}: could not pull {} and there is no local copy: {err}",
                c.image
            );
            return Err(1);
        }
        eprintln!(
            "{TOOL}: could not pull {}; starting the local copy",
            c.image
        );
    }
    Ok(())
}

fn up(c: &Cfg) -> i32 {
    let cpus = match settings(c).and_then(|n| pull(c).map(|()| n)) {
        Ok(n) => n,
        Err(rc) => return rc,
    };
    // The container is reused only when it was started from this image with these settings.
    let id = read(&["image", "inspect", "-f", "{{.Id}}", &c.image]).unwrap_or_default();
    let spec = format!("{id} {} {cpus} {} {}", c.port, c.mem, c.keys);
    let label = format!("{{{{index .Config.Labels \"{SPEC_LABEL}\"}}}}");
    match read(&["inspect", "-f", &label, &c.name]).unwrap_or_default() {
        s if s == spec => {
            if quiet(&["start", &c.name]) != 0 {
                eprintln!("{TOOL}: docker start {} failed", c.name);
                return 1;
            }
            println!("{TOOL}: up ({}, port {})", c.image, c.port);
            return 0;
        }
        s if s.is_empty() => {}
        _ => eprintln!(
            "{TOOL}: the image or a setting changed; replacing {} ends its tmux sessions, the volumes stay",
            c.name
        ),
    }
    create(c, cpus, &spec)
}

/// A fresh container from the image, labelled with the spec it was started from.
fn create(c: &Cfg, cpus: i64, spec: &str) -> i32 {
    quiet(&["rm", "-f", &c.name]);
    // systemd is the image's PID 1: it needs its own /run and a writable cgroup tree to put each unit in. The tree
    // is the host's (cgroupns host), so a root process in the container could move host cgroups; the container is
    // already trusted with sudo and every login it holds.
    let host = fleet_store::hosts::host_name();
    let label = format!("{SPEC_LABEL}={spec}");
    let ports = format!("{}:22", c.port);
    let cpuset = format!("0-{}", cpus - 1);
    let home = format!("{}-home:/home/{USER}", c.name);
    let hostkeys = format!("{}-hostkeys:/etc/ssh/keys", c.name);
    let keys = format!("{}:/etc/fleet-agent/authorized_keys:ro", c.keys);
    #[rustfmt::skip]
    let args = [
        "run", "-d", "--name", &c.name, "--hostname", &host, "--restart", "unless-stopped", "--label", &label,
        "--cgroupns", "host", "-v", "/sys/fs/cgroup:/sys/fs/cgroup:rw", "--tmpfs", "/run", "--tmpfs", "/run/lock",
        "-p", &ports,
        "--cpuset-cpus", &cpuset, "--memory", &c.mem,
        "-v", &home,
        "-v", &hostkeys,
        "-v", &keys,
        &c.image,
    ];
    let rc = fleet_base::status(docker(&args).stdout(Stdio::null()))
        .map(fleet_base::rc_of)
        .unwrap_or(127);
    if rc != 0 {
        return rc;
    }
    println!(
        "{TOOL}: started {} on port {} ({cpus} cores, {})",
        c.image, c.port, c.mem
    );
    0
}

fn status(name: &str) -> i32 {
    let filter = format!("name=^{name}$");
    let _ = fleet_base::status(&mut docker(&[
        "ps",
        "-a",
        "--filter",
        &filter,
        "--format",
        "{{.Names}}  {{.Status}}  {{.Image}}  {{.Ports}}",
    ]));
    let _ = fleet_base::status(&mut docker(&[
        "exec",
        "-u",
        USER,
        name,
        "sh",
        "-c",
        "PATH=$HOME/.local/bin:$PATH fleet-node signin",
    ]));
    // The user's manager runs every unit a lease peer needs; running or degraded means it is up.
    let units = fleet_base::output(&mut docker(&[
        "exec",
        "-u",
        USER,
        "-e",
        RUNTIME,
        name,
        "systemctl",
        "--user",
        "is-system-running",
    ]))
    .map(|o| {
        let mut b = o.stdout;
        b.extend_from_slice(&o.stderr);
        String::from_utf8_lossy(&b)
            .trim_end_matches('\n')
            .to_string()
    })
    .unwrap_or_else(|e| e.to_string());
    println!("user units: {units}");
    0
}

pub fn main(args: &[String]) -> i32 {
    let c = Cfg::from_env();
    match args.first().map(String::as_str).unwrap_or("") {
        "up" => up(&c),
        "down" => {
            if fleet_base::status(docker(&["rm", "-f", &c.name]).stdout(Stdio::null()))
                .is_ok_and(|s| s.success())
            {
                println!("{TOOL}: removed the container; volumes kept");
                0
            } else {
                1
            }
        }
        "status" => status(&c.name),
        "shell" => {
            let home = format!("/home/{USER}");
            let err = Command::new("docker")
                .args([
                    "exec", "-it", "-u", USER, "-e", RUNTIME, "-w", &home, &c.name, "zsh", "-l",
                ])
                .exec();
            eprintln!("{TOOL}: docker: {err}");
            127
        }
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            0
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpus_leave_two_past_four() {
        assert_eq!(default_cpus(8), 6);
        assert_eq!(default_cpus(4), 4);
        assert_eq!(default_cpus(1), 1);
    }

    #[test]
    fn mem_reads_as_docker_megabytes() {
        assert!(default_mem().ends_with('m'));
    }
}
