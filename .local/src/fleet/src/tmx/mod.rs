//! tmx, the server layer: each world (hub, lab, a client's) is its own tmux server on its own
//! socket, declared in `.config/tmux-servers/<world>.conf`, so a stray `kill-server` takes out one
//! world, never all. Moving between them is land.rs, booting one ensure.rs, the picker rows.rs,
//! the last place and recent sessions places.rs, which world a dir or session belongs to worlds.rs
//! (also `tmux-world`), the scratch popup scratch.rs, and the guarded closer close.rs (`tmux-close`).

pub mod close;
pub mod ensure;
pub mod land;
pub mod places;
pub mod rows;
pub mod scratch;
pub mod tm;
pub mod worlds;

use std::path::PathBuf;

const USAGE: &str = "\
tmx: the tmux worlds, one server each.
Verbs: <world> | ensure <world> [<session>] | ls | pick | rows | hop <world> | toggle | client
       | popup <cmd> [arg...] | root <world> | page <world> | goto <world> <session>
       | goto <host>@<server>/<session>[:<window>]  (a fleet worker's session, over ssh)
       | ssh <host>  (a login shell on a fleet host) | open <world> <file> [line]
       | land <world> <last|root|page|session[:window]> [<server>/<session>:<window> to go back to] | back | mark
       | recent [--list | <session>]  (reopen a session closed in the last 7 days, where it was)
       | hop-take <token> | board (Prefix+i) | scratch open|send|popup
       | redirect <verb> [arg...]  (a hop client's key, handed to the machine it came from)
       | reload";

/// `tmx: <msg>` on stderr, exit 1.
pub fn die(msg: &str) -> i32 {
    eprintln!("tmx: {msg}");
    1
}

fn hop_dir() -> PathBuf {
    tm::state("hop")
}

/// (client tty, token) when the client that pressed the key was hopped here from another machine:
/// its environment holds the TMX_HOP_TOKEN land gave it. Where /proc is missing a key acts here.
fn hop_client() -> Option<(String, String)> {
    if fleet_base::var("TMUX").is_empty() {
        return None;
    }
    let info = tm::here(&["display-message", "-p", "#{client_pid}\t#{client_tty}"])?;
    let (pid, tty) = info.trim_end_matches('\n').split_once('\t')?;
    if pid.is_empty() || tty.is_empty() {
        return None;
    }
    let env = std::fs::read(agent_core::live::proc_root().join(pid).join("environ")).ok()?;
    let tok = env
        .split(|b| *b == 0)
        .find_map(|kv| kv.strip_prefix(b"TMX_HOP_TOKEN=".as_slice()))?;
    let tok = String::from_utf8_lossy(tok).into_owned();
    fleet_base::word(&tok).then(|| (tty.to_string(), tok))
}

/// On a hop client, hand the verb to the machine it came from: record it under the client's token,
/// one argument per line, and detach the client with land's HOP_RC. True when handed over.
fn hop_redirect(args: &[&str]) -> bool {
    if args.iter().any(|a| a.contains('\n')) {
        return false;
    }
    let Some((tty, tok)) = hop_client() else {
        return false;
    };
    let dir = hop_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    // A request the home side never read.
    let day = std::time::Duration::from_secs(86400);
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if e.metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|a| a > day))
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let f = dir.join(&tok);
    let body: String = args.iter().map(|a| format!("{a}\n")).collect();
    if agent_core::files::replace(&f, body).is_err() {
        return false;
    }
    if !tm::ok(
        "",
        &[
            "detach-client",
            "-t",
            &tty,
            "-E",
            &format!("exit {}", land::HOP_RC),
        ],
    ) {
        let _ = std::fs::remove_file(&f);
        return false;
    }
    true
}

/// hop-take <token>: print the recorded request and delete it (run on the worker by land).
fn hop_take(tok: &str) -> i32 {
    let f = hop_dir().join(tok);
    if fleet_base::word(tok) {
        if let Ok(text) = std::fs::read_to_string(&f) {
            print!("{text}");
            let _ = std::fs::remove_file(&f);
        }
    }
    0
}

/// Whether a hop client's key was handed to the machine it came from. The verbs a script, a hook
/// or a picker runs act here.
fn redirected(verb: &str, a: &[&str]) -> bool {
    match verb {
        "ls" | "list" | "client" | "popup" | "land" | "mark" | "ensure" | "rows" | "tree-rows"
        | "tree-enter" | "tree-fold" | "reload" | "hop-take" | "goto" | "ssh" | "scratch"
        | "redirect" | "-h" | "--help" => false,
        "pick" => hop_redirect(&["popup", "tmx", verb]),
        _ => hop_redirect(if a.is_empty() { &["pick"] } else { a }),
    }
}

pub fn run(args: &[String]) -> i32 {
    if !tm::has_program("tmux") {
        return die("tmux not installed");
    }
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let verb = a.first().copied().unwrap_or("pick");
    let arg = |i: usize| a.get(i).copied().unwrap_or("");
    if redirected(verb, &a) {
        return 0;
    }
    match verb {
        "ls" | "list" => land::ls(),
        "hop" => land::hop(arg(1)),
        "toggle" => land::toggle(),
        "client" => land::client(),
        "popup" => land::popup(&args[1..]),
        "root" | "page" => land::landing(verb, arg(1)),
        "goto" => land::goto(arg(1), arg(2)),
        "ssh" => land::ssh(arg(1)),
        "open" => ensure::open(arg(1), arg(2), arg(3)),
        "land" => {
            let a = land::Arrive {
                back: arg(3).into(),
                ..Default::default()
            };
            land::land(arg(1), arg(2), &a)
        }
        "back" => land::back(),
        "recent" => places::recent(arg(1)),
        "board" => land::board(),
        "hop-take" => hop_take(arg(1)),
        "redirect" => i32::from(!hop_redirect(&a[1..])),
        "mark" => places::mark(&args[1..]),
        "ensure" => ensure::cmd(arg(1), arg(2)),
        "pick" => rows::pick(),
        "rows" | "tree-rows" | "tree-enter" | "tree-fold" => {
            print!("{}", rows::text(verb, arg(1)));
            0
        }
        "reload" => land::reload(),
        "scratch" => scratch::run(&args[1..]),
        "-h" | "--help" => {
            println!("{USAGE}");
            0
        }
        // `tmx hub` is the common case.
        w => land::hop(w),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{calls::Script, Scratch};

    #[test]
    fn a_hop_request_is_taken_once_and_a_bad_token_reads_nothing() {
        let (s, d) = (Script::new(), Scratch::new("hp"));
        s.env("XDG_STATE_HOME", &d.0.display().to_string());
        std::fs::create_dir_all(hop_dir()).unwrap();
        std::fs::write(hop_dir().join("12.34"), "root\nhub\n").unwrap();
        assert_eq!(hop_take("../12.34"), 0);
        assert!(hop_dir().join("12.34").exists());
        assert_eq!(hop_take("12.34"), 0);
        assert!(!hop_dir().join("12.34").exists());
        assert!(!fleet_base::word("a b") && !fleet_base::word("") && fleet_base::word("1.a_b-c"));
    }

    #[test]
    fn outside_tmux_no_verb_is_redirected() {
        let s = Script::new();
        s.env("TMUX", "")
            .env("TEST_HAS_tmux", "1")
            .env("TMUX_SERVERS_DIR", "/nonexistent");
        assert!(!hop_redirect(&["root", "hub"]));
        assert!(!hop_redirect(&["x\ny"]));
        assert_eq!(run(&["--help".to_string()]), 0);
        let redirect: Vec<String> = ["redirect", "popup", "tmx", "pick"]
            .map(String::from)
            .into();
        assert_eq!(run(&redirect), 1);
    }
}
