//! tmux-close: close a tmux window or session, but never a world session a manifest declares (the
//! hub notes, a project's board): naming one closes only the window given, else nothing (exit 3).
//! Every closer (wind-down, worktree done, the self-close hook) goes through this one check.

use super::worlds;
use std::process::Command;

const USAGE: &str = "usage: tmux-close [-L name | -S path] window <id> | session <name> [--window <id>] | protected <name>";

fn die(msg: &str) -> i32 {
    eprintln!("tmux-close: {msg}");
    2
}

fn tmux(sock: &[String], args: &[&str]) -> i32 {
    let mut c = Command::new("tmux");
    c.args(sock).args(args);
    super::tm::tty(&mut c)
}

pub fn run(args: &[String]) -> i32 {
    let mut a: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut sock: Vec<String> = Vec::new();
    if matches!(a.first(), Some(&"-L") | Some(&"-S")) {
        let Some(v) = a.get(1).filter(|v| !v.is_empty()) else {
            return die(&format!("{} needs a value", a[0]));
        };
        sock = vec![a[0].to_string(), v.to_string()];
        a.drain(..2);
    }
    let arg = |i: usize| a.get(i).copied().unwrap_or("");
    match arg(0) {
        "protected" if !arg(1).is_empty() => match worlds::protected(arg(1)) {
            Some(f) => {
                println!("{}", f.display());
                0
            }
            None => 1,
        },
        "window" if !arg(1).is_empty() => tmux(&sock, &["kill-window", "-t", arg(1)]),
        "session" if !arg(1).is_empty() => {
            let s = arg(1);
            let w = match (arg(2), arg(3)) {
                ("--window", w) if !w.is_empty() => w,
                ("--window", _) => return die("--window needs a value"),
                ("", _) => "",
                (x, _) => return die(&format!("unknown arg: {x}")),
            };
            if let Some(m) = worlds::protected(s) {
                if !w.is_empty() {
                    println!(
                        "tmux-close: {s} is a world session ({}): closing window {w} only",
                        m.display()
                    );
                    return tmux(&sock, &["kill-window", "-t", w]);
                }
                eprintln!(
                    "tmux-close: {s} is a world session ({}): not closed",
                    m.display()
                );
                return 3;
            }
            tmux(&sock, &["kill-session", "-t", &format!("={s}")])
        }
        _ => die(USAGE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{calls::Script, write, Scratch};

    fn world(s: &Script, d: &Scratch) {
        s.env("TMUX_SERVERS_DIR", &d.0.display().to_string());
        write(&d.0.join("hub.conf"), "hub ~/notes\n");
    }

    fn run_(w: &[&str]) -> i32 {
        run(&w.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_world_session_is_never_killed_only_its_named_window() {
        let (s, d) = (Script::new(), Scratch::new("cl"));
        world(&s, &d);
        s.ok("kill-window", "").ok("kill-session", "");
        assert_eq!(run_(&["session", "hub"]), 3);
        assert_eq!(run_(&["-L", "lab", "session", "hub", "--window", "@3"]), 0);
        assert_eq!(run_(&["session", "repo-agent-1"]), 0);
        assert_eq!(
            s.log(),
            [
                "tmux -L lab kill-window -t @3",
                "tmux kill-session -t =repo-agent-1"
            ]
        );
    }

    #[test]
    fn bad_arguments_exit_2() {
        let (s, d) = (Script::new(), Scratch::new("cb"));
        world(&s, &d);
        assert_eq!(run_(&["-L"]), 2);
        assert_eq!(run_(&["session", "x", "--bogus"]), 2);
        assert_eq!(run_(&["session", "x", "--window"]), 2);
        assert_eq!(run_(&[]), 2);
        assert_eq!(run_(&["protected", "hub"]), 0);
        assert_eq!(run_(&["protected", "nope"]), 1);
    }
}
