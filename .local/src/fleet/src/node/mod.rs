//! fleet-node: make this machine a fleet node, and say what it still lacks. `signin` lists what only the
//! human can do here, `ready` what this peer lacks to hold the fleet lease and run every singleton lane,
//! `tools` what it lacks for the tools lease, `publish` writes that to `lease-ready/<host>` in the store,
//! `peers` and `size` read what every machine published, `drill` runs the two live lease drills. `install` is bootstrap bash
//! (installation_scripts/node-install): it runs before this binary can exist.
//! Logins are never copied here (Auth-State Safety): the human pushes each token.

mod cpu;
pub(crate) use cpu::cpuset_len;
mod drill;
mod needs;
mod peers;

use crate::ask::sys::{run, Opt, Ran};
use std::path::PathBuf;

pub use needs::KUBE_NEEDS;

const USAGE: &str = "usage: fleet-node install|signin|tools|ready [claude|tools]|files|publish|size|peers [--names] [--tools]|peers --homes|kubeconfig|drill failover|drill lease-page";

const HELP: &str = "fleet-node - make this machine a fleet node, and say what it still lacks.

Usage:
  fleet-node install [--no-sudo] [install.sh args]
      the whole agent runtime, unattended: install.sh --yes --only base,fleet,dotfiles (node-install).
  fleet-node signin
      what only the human can do here, one line each: each Claude account with no setup token, gh, the
      private overlay, codex where the roster runs it. Nothing and exit 0 when none is left.
  fleet-node ready [claude|tools]
      whether this peer can hold the fleet lease and run every singleton lane: one line per need it lacks,
      exit 1; nothing and exit 0 when it lacks none. `claude`: exit 0 when every Claude account has a token
      here (fleet-dispatch's kit check). `tools`: also each need of the tools lease.
  fleet-node tools
      whether this machine may take the tools lease (rbw unlocked, codex login, sops age key, ansible,
      admin cluster contexts, tools mounts). Local reads only, no network: fleet-lease asks it before each take.
  fleet-node files
      the path of each key file `ready` checks, one a line.
  fleet-node publish
      write what `ready` found to lease-ready/<host> in the store and push it, with this machine's cores and
      each lease's busiest 15 minutes here (fleet-node-publish.timer, every machine).
  fleet-node size
      what each lease's singletons used here and the holder size every machine's measure gives.
  fleet-node peers [--names] [--tools] | peers --homes
      one line per machine that published; exit 1 under FLEET_LEASE_MIN_READY (2). --homes: each lease home,
      OK or RED, for the Sentinel watch fleet-homes-ready.
  fleet-node kubeconfig
      the kubeconfig the fleet reads home-k3s with here: the scoped account's, else kubectl's own
  fleet-node drill failover [--taker HOST] [--dry-run]
      the human's failover drill, run on the lease holder: pins the fleet lease to the taker, checks it
      holds and works there, pins it back (any exit pins it back). --help for the steps.
  fleet-node drill lease-page [--lease NAME] [--dry-run]
      the holder-down page drill on a scratch pinned lease: the page must fire within 420 s and clear on
      the holder's return. Any peer runs it, an agent session included. --help for the steps.
";

/// What every check reads: where this binary's checkout is, this machine's name, the two dotfiles
/// checkouts and the fleet-lease tool. Settings are read from the environment where they are used.
pub(crate) struct Ctx {
    pub me: String,
    pub home: String,
    pub local: PathBuf,
    pub dotfiles: PathBuf,
    pub public: String,
    pub private: String,
    pub lease: String,
}

impl Ctx {
    fn new() -> Result<Ctx, String> {
        let local = fleet_base::checkout::local()?;
        let home = agent_core::paths::home_or_empty_string();
        let dotfiles = local.parent().map(PathBuf::from).unwrap_or_default();
        Ok(Ctx {
            me: fleet_store::hosts::this_host(),
            public: fleet_base::var_or("DOTFILES", &format!("{home}/.dotfiles")),
            private: fleet_base::var_or("DOTFILES_PRIVATE", &format!("{home}/.dotfiles-private")),
            lease: fleet_base::var_or(
                "FLEET_NODE_LEASE",
                &local.join("bin/fleet-lease").display().to_string(),
            ),
            home,
            local,
            dotfiles,
        })
    }

    /// A tool of this checkout's `.local/bin`.
    pub fn bin(&self, name: &str) -> String {
        self.local.join("bin").join(name).display().to_string()
    }

    /// `$HOME/<rel>`.
    pub fn under_home(&self, rel: &str) -> String {
        format!("{}/{rel}", self.home)
    }

    /// `${XDG_CONFIG_HOME:-$HOME/.config}/<rel>`.
    pub fn config(&self, rel: &str) -> String {
        format!(
            "{}/{rel}",
            fleet_base::var_or("XDG_CONFIG_HOME", &self.under_home(".config"))
        )
    }
}

/// `words` with a deadline (`timeout <secs>`; 0 for none): stdout kept, stderr dropped or kept.
pub(crate) fn go(words: &[&str], secs: u64, keep_err: bool, env: &[(&str, &str)]) -> Ran {
    let t = secs.to_string();
    let mut w: Vec<&str> = Vec::new();
    if secs > 0 {
        w.extend(["timeout", t.as_str()]);
    }
    w.extend_from_slice(words);
    run(
        &w,
        &Opt {
            quiet: !keep_err,
            capture_err: keep_err,
            env,
            ..Opt::default()
        },
    )
}

/// Only the exit of `words`, everything it prints dropped.
pub(crate) fn ok(words: &[&str], secs: u64) -> bool {
    let t = secs.to_string();
    let mut w: Vec<&str> = Vec::new();
    if secs > 0 {
        w.extend(["timeout", t.as_str()]);
    }
    w.extend_from_slice(words);
    run(&w, &Opt::silent()).code == 0
}

/// The first line of `s`, cut to `n` characters (`head -n 1 | cut -c1-n`).
pub(crate) fn first_line(s: &str, n: usize) -> String {
    s.lines().next().unwrap_or("").chars().take(n).collect()
}

/// A setting that must be whole digits, as bash's `[[ $v =~ ^[0-9]+$ ]]` reads it (acct::route's count).
pub(crate) fn digits(s: &str) -> Option<u64> {
    crate::count(s).and_then(|n| u64::try_from(n).ok())
}

/// `date -d @t '+%m-%d %H:%M'`, local time.
pub(crate) fn md_hm(t: i64) -> String {
    let m = fleet_base::clock::local_minute(t);
    [&m[5..10], &m[11..16]].join(" ")
}

/// A path as `printf %q` writes it for a shell.
pub(crate) fn pq(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if !(c.is_ascii_alphanumeric() || "_/.:@%+=,-".contains(c)) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The lines of a command's report, printed one a line; exit 1 when there is any.
fn report(lines: &[String]) -> i32 {
    if lines.is_empty() {
        return 0;
    }
    println!("{}", lines.join("\n"));
    1
}

/// `fleet-node <verb> ...`'s exit code.
pub fn run_cli(args: &[String]) -> i32 {
    let word = args.first().map(String::as_str).unwrap_or("");
    if matches!(word, "-h" | "--help" | "help") {
        print!("{HELP}");
        return 0;
    }
    if !matches!(
        word,
        "install"
            | "signin"
            | "tools"
            | "ready"
            | "files"
            | "publish"
            | "size"
            | "peers"
            | "drill"
            | "kubeconfig"
    ) {
        eprintln!("{USAGE}");
        return 2;
    }
    let c = match Ctx::new() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("fleet-node: {e}");
            return 78; // mechanism: sysexits EX_CONFIG
        }
    };
    let rest: Vec<&str> = args[1..].iter().map(String::as_str).collect();
    match word {
        "install" => install(&c, &rest),
        "signin" => report(&needs::missing(&c)),
        "tools" => report(&needs::tools_needs(&c)),
        "files" => {
            for (path, _) in needs::lease_files(&c) {
                if !path.is_empty() {
                    println!("{path}");
                }
            }
            0
        }
        "publish" => peers::publish(&c),
        "size" => {
            if !rest.is_empty() {
                eprintln!("usage: fleet-node size");
                return 2;
            }
            cpu::holder_size(&c)
        }
        "peers" => peers::peers_verb(&c, &args[1..]),
        "drill" => drill::run(&c, &args[1..]),
        "kubeconfig" => {
            println!("{}", crate::kubeconfig::path(&c.home));
            0
        }
        _ => ready(&c, &rest),
    }
}

/// `install`: the bootstrap bash (node-install) as a child, its output straight through, its exit code this one's.
fn install(c: &Ctx, rest: &[&str]) -> i32 {
    let script = c
        .dotfiles
        .join(".local/src/installation_scripts/node-install")
        .display()
        .to_string();
    let mut cmd = std::process::Command::new("bash");
    cmd.arg(&script).args(rest);
    fleet_base::status(&mut cmd).map_or(127, fleet_base::rc_of)
}

/// `ready [claude|tools]`; words after the first are ignored, as the bash did.
fn ready(c: &Ctx, rest: &[&str]) -> i32 {
    match rest {
        ["claude", ..] => i32::from(!needs::unsigned_accounts(c).is_empty()),
        ["tools", ..] => {
            let mut all = needs::lease_needs(c, None);
            all.extend(needs::tools_needs(c));
            report(&all)
        }
        [] => report(&needs::lease_needs(c, None)),
        _ => {
            eprintln!("usage: fleet-node ready [claude|tools]");
            2
        }
    }
}
