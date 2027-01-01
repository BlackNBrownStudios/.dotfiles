//! `agent-core build <verb>`: build limits and the build queue ([`crate::build`]) for a shell, a session and an ssh
//! caller. Every cargo build of our tools runs through it.
//!
//! - `run [--need release|test|light|MiB] [--wait S] [--cap S] [--jobs N] [--next] [--first] [--quiet] -- CMD...`:
//!   one build from start to end: its turn (room for a test build by default, since what a session or ssh caller
//!   runs is often `cargo test`), then CMD in its scope, under `timeout S` with --cap; exits with CMD's code, or 75
//!   or 76 with the reason on stderr when it never started (--quiet says neither that nor its waits). cargo fmt and
//!   rustfmt compile nothing: they take no turn and run at a build's priority alone, as any CMD does with --idle (a
//!   host-wide step that yields to sessions: dotfiles-autopull's deploy).
//! - `run --ticket PATH [--jobs N] [--cap S] -- CMD...`: CMD in the turn a shell took with `turn`, exec'd in place so
//!   the shell's own timeout and pid reach it.
//! - `turn --fd N DOT [--need ...] [--wait S] [--next] [--first] [--quiet]`: take a turn on the ticket the shell
//!   opened on fd N at DOT (a dot name in runs/), which stays the shell's until it closes fd N; prints the ticket's
//!   path; 75, 76 or 1 as `run`.
//! - `claim --fd N`: take the deploy's claim on build.first, opened on fd N; exit 1 when it was not taken.
//! - `why RC`: what exit RC of a turn means.

use super::usage;
use crate::build::{self, Ask, Host, Ticket, Turn};
use std::ffi::OsString;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;

const SHAPE: &str = "build: run [OPTS] -- CMD... | turn --fd N DOT [OPTS] | claim --fd N | why RC";

#[derive(Default)]
struct Opts {
    need: Option<u64>,
    wait: Option<i64>,
    cap: Option<u64>,
    jobs: Option<u64>,
    fd: Option<i32>,
    ticket: Option<PathBuf>,
    next: bool,
    first: bool,
    quiet: bool,
    idle: bool,
    rest: Vec<String>,
}

impl Opts {
    fn ask(&self, need: u64) -> Ask {
        Ask {
            need: self.need.unwrap_or(need),
            next: self.next,
            first: self.first,
            wait: self.wait,
        }
    }
}

pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("build: no verb");
    };
    let o = match parse(rest, verb == "run") {
        Ok(o) => o,
        Err(e) => return usage(&format!("build {verb}: {e}")),
    };
    match (verb.as_str(), o.rest.as_slice()) {
        ("run", [_, ..]) if o.fd.is_none() => run_cmd(&o),
        ("turn", [dot]) if o.fd.is_some() && o.ticket.is_none() => turn(&o, dot),
        ("claim", []) if o.fd.is_some() => i32::from(!build::claim(o.fd.unwrap_or(-1))),
        ("why", [rc]) => match rc.parse() {
            Ok(rc) => {
                println!("{}", build::why(rc));
                0
            }
            Err(_) => usage(&format!("build why: '{rc}' is no exit code")),
        },
        _ => usage(SHAPE),
    }
}

/// The options and the words left. With `cmd` (run) the first other word starts CMD, whose own options are its own;
/// otherwise options may follow a word, as `turn --fd N DOT [OPTS]` has them.
fn parse(args: &[String], cmd: bool) -> Result<Opts, String> {
    let mut o = Opts::default();
    let mut it = args.iter();
    fn val<'a>(
        it: &mut impl Iterator<Item = &'a String>,
        name: &str,
    ) -> Result<&'a String, String> {
        it.next().ok_or_else(|| format!("{name} needs a value"))
    }
    fn num<T: std::str::FromStr>(v: &str, name: &str) -> Result<T, String> {
        v.parse().map_err(|_| format!("{name} '{v}' is no number"))
    }
    while let Some(a) = it.next() {
        match a.as_str() {
            "--need" => {
                let v = val(&mut it, a)?;
                o.need = Some(
                    build::need_of(v)
                        .ok_or_else(|| format!("--need '{v}': release, test, light or MiB"))?,
                );
            }
            "--wait" => o.wait = Some(num::<u32>(val(&mut it, a)?, a)?.into()),
            "--cap" => o.cap = Some(num(val(&mut it, a)?, a)?),
            "--jobs" => o.jobs = Some(num(val(&mut it, a)?, a)?),
            "--fd" => o.fd = Some(num(val(&mut it, a)?, a)?),
            "--ticket" => o.ticket = Some(val(&mut it, a)?.into()),
            "--next" => o.next = true,
            "--first" => o.first = true,
            "--quiet" => o.quiet = true,
            "--idle" => o.idle = true,
            "--" => break,
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            _ => {
                o.rest.push(a.clone());
                if cmd {
                    break;
                }
            }
        }
    }
    o.rest.extend(it.cloned());
    Ok(o)
}

fn run_cmd(o: &Opts) -> i32 {
    let cmd: Vec<OsString> = o.rest.iter().map(OsString::from).collect();
    let capped = |argv: Vec<OsString>| -> Vec<OsString> {
        let cap = o
            .cap
            .map(|s| [OsString::from("timeout"), s.to_string().into()]);
        cap.into_iter().flatten().chain(argv).collect()
    };
    if o.idle || build::compiles_nothing(&cmd) {
        return exec(&capped(build::idle(&cmd)));
    }
    let host = Host::from_env();
    if let Some(t) = &o.ticket {
        let Some(turn) = Turn::read(t) else {
            eprintln!("agent-core build: {} holds no admitted turn", t.display());
            return 1;
        };
        return exec(&capped(host.argv(&turn, o.jobs, &cmd)));
    }
    let turn = match build::take(&host, &o.ask(build::TEST_NEED_MB), Ticket::Own, &mut say(o)) {
        Ok(t) => t,
        Err(rc) => {
            if !o.quiet {
                eprintln!(
                    "agent-core build: {}, not run: {}",
                    build::why(rc),
                    o.rest.join(" ")
                );
            }
            return rc;
        }
    };
    // The ticket is open close-on-exec, so CMD never holds it; this process does until CMD ends.
    let Some(mut c) = build::command(&capped(host.argv(&turn, o.jobs, &cmd))) else {
        return 1;
    };
    let code = match fleet_base::status(&mut c) {
        Ok(s) => s
            .code()
            .or_else(|| s.signal().map(|n| 128 + n))
            .unwrap_or(1),
        Err(e) => {
            eprintln!("agent-core build: {}: {e}", o.rest[0]);
            127
        }
    };
    drop(turn);
    code
}

/// Each waiting line of a turn on stderr, none with --quiet.
fn say(o: &Opts) -> impl FnMut(&str) {
    let quiet = o.quiet;
    move |l| {
        if !quiet {
            eprintln!("{l}");
        }
    }
}

/// Replace this process with argv; 127 when it cannot.
fn exec(argv: &[OsString]) -> i32 {
    let Some(mut c) = build::command(argv) else {
        return 1;
    };
    let e = c.exec();
    eprintln!("agent-core build: {}: {e}", argv[0].to_string_lossy());
    127
}

fn turn(o: &Opts, dot: &str) -> i32 {
    let ticket = Ticket::Fd(o.fd.unwrap_or(-1), dot.into());
    match build::take(
        &Host::from_env(),
        &o.ask(build::NEED_MB),
        ticket,
        &mut say(o),
    ) {
        Ok(t) => {
            println!("{}", t.ticket.display());
            0
        }
        Err(rc) => rc,
    }
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_read() {
        let usage = fleet_base::EX_USAGE;
        assert_eq!(code(&[]), usage);
        assert_eq!(code(&["bogus"]), usage);
        assert_eq!(code(&["run"]), usage);
        assert_eq!(code(&["run", "--"]), usage);
        assert_eq!(code(&["run", "--need", "huge", "--", "cargo"]), usage);
        assert_eq!(code(&["run", "--wait"]), usage);
        assert_eq!(code(&["run", "--wait", "-1", "--", "cargo"]), usage);
        assert_eq!(code(&["run", "--bogus", "cargo"]), usage);
        assert_eq!(code(&["turn", "runs/.build-1-1"]), usage);
        assert_eq!(code(&["turn", "--fd", "7"]), usage);
        assert_eq!(code(&["claim"]), usage);
        assert_eq!(code(&["why"]), usage);
        assert_eq!(code(&["why", "x"]), usage);
    }

    #[test]
    fn turn_takes_options_after_its_dot_and_run_leaves_cmds_own_to_cmd() {
        let words = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let o = super::parse(
            &words(&[
                "--fd", "7", "runs/.b", "--wait", "5", "--need", "light", "--next",
            ]),
            false,
        );
        let o = o.expect("autopull's turn call parses");
        assert_eq!(
            (o.rest, o.fd, o.wait, o.next),
            (words(&["runs/.b"]), Some(7), Some(5), true)
        );
        let o = super::parse(&words(&["cargo", "build", "--quiet"]), true)
            .expect("a bare command parses");
        assert_eq!(
            (o.rest, o.quiet),
            (words(&["cargo", "build", "--quiet"]), false)
        );
    }

    #[test]
    fn why_names_each_exit() {
        assert_eq!(code(&["why", "76"]), 0);
    }
}
