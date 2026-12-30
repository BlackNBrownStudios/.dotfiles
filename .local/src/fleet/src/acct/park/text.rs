//! What park, unpark and move say and decide from text alone: the target split, the refusals, the
//! resume prompt and command, the flags a resume keeps, and the shell and dialog readers. No tmux,
//! no /proc, no process: each takes its facts as arguments.

use crate::store::text::cut;
use agent_core::conf::shell_quote;

/// The `from` of a session that ran on the gateway, the name agent-panel gives it: never an account dir.
pub const GATEWAY_FROM: &str = agent_core::account::GATEWAY;
/// The one flag kept only for some values: a settings file (the hand window) holds for the resumed
/// session too, while a lane sandbox's inline JSON is built for one start.
const CARRY_FILE: &str = "--settings";
/// Flags a resumed claude keeps from the one it replaces, with a value; the rest (a brief, --resume) are spent.
const CARRY_VALUE: [&str; 3] = ["--model", "--permission-mode", "--disallowedTools"];
const CARRY_BARE: [&str; 2] = [
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
];

/// A target, `[server/]session[:window]` or `[server/]%pane`, split.
#[derive(Debug, Default, PartialEq)]
pub struct Target {
    pub server: String,
    pub session: String,
    pub window: String,
    pub pane: String,
}

pub fn split_target(t: &str) -> Option<Target> {
    let mut out = Target::default();
    let mut rest = t;
    if let Some((srv, tail)) = rest.split_once('/') {
        if srv.is_empty() {
            return None;
        }
        out.server = srv.into();
        rest = tail;
    }
    if rest.is_empty() || rest.contains('/') {
        return None;
    }
    if let Some(id) = rest.strip_prefix('%') {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        out.pane = rest.into();
    } else if let Some((ses, win)) = rest.split_once(':') {
        if ses.is_empty() || win.is_empty() || win.contains(':') {
            return None;
        }
        out.session = ses.into();
        out.window = win.into();
    } else {
        out.session = rest.into();
    }
    Some(out)
}

/// Why this session's claude must not exit now, or `None` when it may. A session with background
/// shells exits only with --stop-shells: the /exit dialog's other way out, "Move to background",
/// forks the conversation into a `claude daemon` session that stays on the old account.
pub fn hold_refusal(verb: &str, status: &str, stop: bool) -> Option<String> {
    match status {
        "busy" => Some(format!("busy mid-turn; {verb} it once the turn ends")),
        "waiting" => Some("waiting in a permission or question dialog; answer it first".into()),
        "shell" if !stop => Some(format!("background shells are running; {verb} it once they finish, or pass --stop-shells to stop them")),
        "shell" | "idle" => None,
        other => Some(format!(
            "unknown session status '{}'",
            if other.is_empty() { "none" } else { other }
        )),
    }
}

/// An account (or none) a move would go to: the usage row's score (the fuller window, percent),
/// name, dir and note.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Dest {
    pub score: Option<f64>,
    pub name: String,
    pub dir: String,
    pub note: String,
}

/// Why this session must not move, or `None` when it may: `hold_refusal`, then whether the
/// account it would move to has room for it. That is the best one, or with `chosen`, the one --to named.
pub fn refusal(status: &str, from: &str, to: &Dest, stop: bool, chosen: bool) -> Option<String> {
    if let Some(why) = hold_refusal("move", status, stop) {
        return Some(why);
    }
    let Some(score) = to.score else {
        return Some(if chosen {
            format!(
                "no usage data for {}, so it is not known to have room",
                to.name
            )
        } else {
            "no usage data, so no account is known to have room".into()
        });
    };
    if score >= 100.0 {
        return Some(if chosen {
            format!("{} has no room ({})", to.name, to.note)
        } else {
            format!("no account has room (the best is {}: {})", to.name, to.note)
        });
    }
    if from == to.dir {
        return Some(if chosen {
            format!("already on {} ({})", to.name, to.note)
        } else {
            format!(
                "already on {}, the account with the most room ({})",
                to.name, to.note
            )
        });
    }
    None
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Kind {
    Local,
    Remote,
    Other,
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '-')
}

/// Every index `needle` starts at in `hay`.
fn finds<'a>(hay: &'a str, needle: &'a str) -> impl Iterator<Item = usize> + 'a {
    hay.match_indices(needle).map(|(i, _)| i)
}

/// `needle` in `hay` with no word character (alphanumeric, `_`, `.`, `-`) on either side.
fn bounded(hay: &str, needle: &str) -> bool {
    finds(hay, needle).any(|i| {
        let before = hay[..i].chars().next_back();
        let after = hay[i + needle.len()..].chars().next();
        !before.is_some_and(word_char) && !after.is_some_and(word_char)
    })
}

/// `gh`, then each of `words`, each after one or more spaces.
fn gh_words(cmd: &str, words: &[&str]) -> bool {
    finds(cmd, "gh").any(|i| {
        let mut rest = &cmd[i + 2..];
        words.iter().all(|w| {
            let t = rest.trim_start();
            let ok = t.len() < rest.len() && t.starts_with(w);
            rest = t.strip_prefix(w).unwrap_or(t);
            ok
        })
    })
}

/// `until|while <...> gh <...>; do <...> sleep`: a poll loop on GitHub.
fn gh_loop(cmd: &str) -> bool {
    ["until", "while"].iter().any(|kw| {
        finds(cmd, kw).any(|i| {
            let before = cmd[..i].chars().next_back();
            let after = cmd[i + kw.len()..].chars().next();
            let opens = before.is_none_or(|c| c.is_whitespace() || ";&|({".contains(c));
            if !opens || !after.is_some_and(char::is_whitespace) {
                return false;
            }
            let body = &cmd[i + kw.len() + after.map_or(0, char::len_utf8)..];
            body.match_indices("gh").any(|(g, _)| {
                let tail = &body[g + 2..];
                tail.chars()
                    .next()
                    .is_some_and(|c| c.is_whitespace() && do_sleep(&tail[c.len_utf8()..]))
            })
        })
    })
}

/// `; <spaces> do <space> ... sleep` somewhere in `s`.
fn do_sleep(s: &str) -> bool {
    finds(s, ";").any(|i| {
        let t = s[i + 1..].trim_start();
        t.strip_prefix("do")
            .and_then(|r| r.chars().next().filter(|c| c.is_whitespace()).map(|_| r))
            .is_some_and(|r| r.contains("sleep"))
    })
}

/// `local` is a gate, suite or Unity run on this machine: stopping it throws the run away.
/// `remote` is a wait on GitHub (`gh-run-wait`, `gh run watch`, `gh pr checks --watch`, an `until
/// ... gh ...; do sleep` loop): the run goes on without it, and a resumed session re-checks it in
/// one call. A command that is both is local.
pub fn shell_kind(cmd: &str) -> Kind {
    let unity = finds(cmd, "Unity").any(|i| {
        cmd[..i]
            .chars()
            .next_back()
            .is_none_or(|c| c == '/' || c.is_whitespace())
            && cmd[i + 5..].chars().next().is_none_or(char::is_whitespace)
    });
    if ["ci-gate.sh", "suite.sh", "run.sh"]
        .iter()
        .any(|n| bounded(cmd, n))
        || unity
        || cmd.contains("-batchmode")
    {
        Kind::Local
    } else if bounded(cmd, "gh-run-wait")
        || gh_words(cmd, &["run", "watch"])
        || gh_loop(cmd)
        || (gh_words(cmd, &["pr", "checks"]) && cmd.contains("--watch"))
    {
        Kind::Remote
    } else {
        Kind::Other
    }
}

/// A background shell of a claude: its pid and the whole command (shell_kind reads its tail; a
/// listing cuts it).
#[derive(Debug, Clone, PartialEq)]
pub struct Shell {
    pub pid: String,
    pub cmd: String,
}

impl Shell {
    /// `pid  command`, as a listing prints it.
    pub fn line(&self) -> String {
        format!("{}  {}", self.pid, self.cmd)
    }
}

/// Why park must not stop these shells, or `None` when every one is a remote wait. A local run is
/// named first: it is the costly one to lose.
pub fn shells_refusal(shells: &[Shell]) -> Option<String> {
    for kind in [Kind::Local, Kind::Other] {
        for s in shells {
            let cmd = s.cmd.trim();
            if s.pid.is_empty() || shell_kind(cmd) != kind {
                continue;
            }
            let c = cut(cmd, 80);
            return Some(if kind == Kind::Local {
                format!("a local gate or suite is running ({}: {c}); stopping it throws the run away, so park it once the run ends", s.pid)
            } else {
                format!(
                    "a background shell is not a remote wait ({}: {c}); park it once it ends",
                    s.pid
                )
            });
        }
    }
    None
}

/// The number of /exit's "Exit and stop tasks" option on the screen.
pub fn dialog_choice(screen: &str) -> Option<char> {
    const OPTION: &str = ". Exit and stop tasks";
    finds(screen, OPTION).find_map(|i| screen[..i].chars().next_back().filter(char::is_ascii_digit))
}

/// The CARRY flags of a command line (its first word, `claude`, is skipped), each shell-quoted
/// and followed by a space.
pub fn carry_flags(argv: &[String]) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut i = 1;
    while i < argv.len() {
        let a = argv[i].as_str();
        if CARRY_BARE.contains(&a) {
            out.push(a);
        }
        for f in CARRY_VALUE.into_iter().chain([CARRY_FILE]) {
            let next = argv.get(i + 1).map_or("", String::as_str);
            let kept = |v: &str| f != CARRY_FILE || !v.trim_start().starts_with('{');
            if a == f && !next.is_empty() {
                if kept(next) {
                    out.extend([a, next]);
                }
                i += 1;
                break;
            } else if let Some(v) = a.strip_prefix(f).and_then(|r| r.strip_prefix('=')) {
                if kept(v) {
                    out.extend([f, v]);
                }
            }
        }
        i += 1;
    }
    out.iter().map(|w| format!("{} ", shell_quote(w))).collect()
}

/// What the resumed session is told: a move's reason, or a park's cause (`why` is the ledger's),
/// the PR and the event that woke a pr park.
pub fn resume_prompt(
    why: &str,
    from: &str,
    to: &str,
    status: &str,
    pr: &str,
    event: &str,
) -> String {
    if why == "move" {
        let (mut old, mut because) = (
            format!("the {from} Claude account"),
            format!("{from} is out of usage"),
        );
        if from == GATEWAY_FROM {
            old = "the Lazer gateway".into();
            because = "the gateway refused it on budget".into();
        }
        let mut p = format!("This session was moved from {old} to {to}, because {because}. Nothing else changed: same conversation, same worktree. Pick up where you left off.");
        if status == "shell" {
            p.push_str(" The move stopped your background shells: restart any you still need.");
        }
        return p;
    }
    let ref_or = |d: &str| {
        if pr.is_empty() {
            d.to_string()
        } else {
            pr.to_string()
        }
    };
    let cause = match why {
        "budget" => "at a budget checkpoint, its queue item past its budget: its claude exited at the end of a turn, and it now runs one more budget before the next".into(),
        "human" => "by the human (the hub's Park)".into(),
        "pr" => format!("waiting on {}: its claude exited while that PR's checks or merge were pending", ref_or("its PR")),
        _ => "to save Claude usage: its claude exited while it waited".into(),
    };
    let mut p = format!("This session was parked {cause}, and it is now resumed on the {to} account. Same conversation, same worktree.");
    let sp = if pr.is_empty() {
        String::new()
    } else {
        format!(" {pr}")
    };
    // The event that woke it (unpark --event) is its next step.
    p.push_str(&match (why, event) {
        ("pr", "merged") => format!(" Your PR{sp} merged: settle what the landing leaves (its record, the plan's Results) and wind down."),
        ("pr", "red") => format!(" Your PR{sp} is red: fix-ci on it."),
        ("pr", "closed") => format!(" Your PR{sp} was closed without a merge: find out why before you carry on."),
        ("pr", _) => format!(" Re-read {}'s checks and merge state before you carry on.", ref_or("that PR")),
        _ => " Whatever you were waiting on (CI, a PR, a review, a hold) may have moved while you were parked, so re-check it before you carry on.".into(),
    });
    if status == "shell" {
        p.push_str(" Parking stopped your background waits: check what they watched directly instead of restarting them.");
    }
    p
}

/// The pieces `resume_cmd` joins.
pub struct Resume<'a> {
    pub direct: bool,
    pub cwd: &'a str,
    pub to: &'a str,
    pub base: &'a str,
    pub prompt: &'a str,
    /// `CLAUDE_CODE_OAUTH_TOKEN=... ` or nothing: straight before claude, so a launch env's
    /// `env -u CLAUDE_CODE_OAUTH_TOKEN` (which drops an inherited one) comes first.
    pub token: &'a str,
    /// The launch env of a claude that is its pane's own process (it runs no rc file).
    pub launch_env: &'a str,
}

/// The env prefix for an account's config dir. Main (empty) unsets it: a pane gets the tmux server's
/// environment, which may carry an alt account.
pub fn account_env(dir: &str) -> String {
    if dir.is_empty() {
        "env -u CLAUDE_CONFIG_DIR ".into()
    } else {
        format!("CLAUDE_CONFIG_DIR={} ", shell_quote(dir))
    }
}

/// The command that resumes the session on that account: run as the pane's process when direct,
/// typed into the pane's shell (after a cd) when not.
pub fn resume_cmd(r: &Resume) -> String {
    let mut c = format!("{}{} {}", r.token, r.base, shell_quote(r.prompt));
    if r.direct {
        c = format!("{}{c}", r.launch_env);
    }
    c = format!("{}{c}", account_env(r.to));
    if !r.direct {
        c = format!("cd {} && {c}", shell_quote(r.cwd));
    }
    c
}

/// park's own flags and the verb's, read.
#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub what: String,
    pub server: String,
    pub dry: bool,
    pub stop: bool,
    pub to_name: String,
    pub reason: String,
    pub for_item: String,
    pub pr: String,
    pub cancel_ci: bool,
}

fn lower_word(v: &str) -> bool {
    let mut cs = v.chars();
    cs.next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
}

/// park's own flag: for park only, and the value of --why, --for (a lowercase word) or --pr
/// (`<owner>/<repo>#<N>`).
fn park_arg_ok(verb: &str, flag: &str, v: &str) -> Result<(), String> {
    if verb != "park" {
        return Err(format!("claude-acct: {verb}: {flag} is for park"));
    }
    let (ok, need) = if flag == "--pr" {
        (agent_core::forge::pr_ref(v), "<owner>/<repo>#<N>")
    } else {
        (lower_word(v), "a lowercase word")
    };
    ok.then_some(())
        .ok_or(format!("claude-acct: {verb}: {flag} needs {need}"))
}

/// The command line of park or move (`verb`), or the line to print before exiting 2.
pub fn parse_args(verb: &str, args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |need: Option<&str>| match it.next() {
            Some(v) if !v.is_empty() => Ok(v.clone()),
            _ => Err(format!(
                "claude-acct: {verb}: {arg} needs {}",
                need.unwrap_or("a value")
            )),
        };
        match arg.as_str() {
            "--server" => a.server = value(None)?,
            "--to" => {
                if verb != "move" {
                    return Err(format!("claude-acct: {verb}: --to is for move"));
                }
                a.to_name = value(Some("an account name"))?;
            }
            "--why" | "--for" | "--pr" => {
                let v = it.next().map_or("", String::as_str);
                park_arg_ok(verb, arg, v)?;
                match arg.as_str() {
                    "--why" => a.reason = v.into(),
                    "--for" => a.for_item = v.into(),
                    _ => a.pr = v.into(),
                }
            }
            "--dry-run" => a.dry = true,
            "--stop-shells" => a.stop = true,
            "--cancel-ci" => a.cancel_ci = true,
            f if f.starts_with('-') => {
                return Err(format!("claude-acct: {verb}: unknown flag '{f}'"))
            }
            w if a.what.is_empty() => a.what = w.into(),
            _ => return Err(format!("claude-acct: {verb}: one session at a time")),
        }
    }
    if a.what.is_empty() {
        return Err(format!(
            "claude-acct: {verb}: name the tmux session, window or pane to {verb}"
        ));
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dest(score: Option<f64>, name: &str, dir: &str, note: &str) -> Dest {
        Dest {
            score,
            name: name.into(),
            dir: dir.into(),
            note: note.into(),
        }
    }

    #[test]
    fn move_refuses_a_busy_session_a_dialog_and_an_unknown_status() {
        let to = dest(Some(10.0), "alt", "/a", "5h 1%");
        assert_eq!(
            refusal("busy", "", &to, false, false).unwrap(),
            "busy mid-turn; move it once the turn ends"
        );
        assert!(refusal("waiting", "", &to, false, false)
            .unwrap()
            .contains("permission or question dialog"));
        assert_eq!(
            refusal("compacting", "", &to, false, false).unwrap(),
            "unknown session status 'compacting'"
        );
        assert_eq!(
            hold_refusal("move", "", false).unwrap(),
            "unknown session status 'none'"
        );
    }

    #[test]
    fn move_refuses_when_no_account_has_room_or_nothing_is_known_about_room() {
        let full = dest(Some(100.0), "alt", "/a", "5h 2%, 7d 100%");
        assert_eq!(
            refusal("idle", "", &full, false, false).unwrap(),
            "no account has room (the best is alt: 5h 2%, 7d 100%)"
        );
        assert_eq!(
            refusal("idle", "", &full, false, true).unwrap(),
            "alt has no room (5h 2%, 7d 100%)"
        );
        assert!(refusal(
            "idle",
            "",
            &dest(Some(99.5), "alt", "/a", "x"),
            false,
            false
        )
        .is_none());
        assert!(refusal("idle", "", &Dest::default(), false, false)
            .unwrap()
            .contains("no usage data"));
        assert_eq!(
            refusal("idle", "", &dest(None, "alt", "", ""), false, true).unwrap(),
            "no usage data for alt, so it is not known to have room"
        );
    }

    #[test]
    fn move_refuses_a_session_with_background_shells_unless_told_to_stop_them() {
        let to = dest(Some(10.0), "alt", "/a", "5h 1%");
        assert!(refusal("shell", "", &to, false, false)
            .unwrap()
            .contains("pass --stop-shells"));
        assert!(refusal("shell", "", &to, true, false).is_none());
    }

    #[test]
    fn move_refuses_a_session_already_on_the_account_with_the_most_room() {
        let alt = dest(Some(10.0), "alt", "/a", "5h 1%");
        assert!(refusal("shell", "/a", &alt, true, false)
            .unwrap()
            .contains("already on alt"));
        let main = dest(Some(10.0), "main", "", "5h 1%");
        assert!(refusal("idle", "", &main, false, false)
            .unwrap()
            .contains("already on main"));
        assert_eq!(refusal("idle", "/a", &main, false, true), None);
        assert_eq!(refusal("idle", "", &alt, false, true), None);
        assert_eq!(
            refusal("idle", "/a", &alt, false, true).unwrap(),
            "already on alt (5h 1%)"
        );
    }

    #[test]
    fn the_background_shell_dialog_is_answered_by_its_own_option_number() {
        let first = "  Background work is running\n  \u{276f} 1. Exit and stop tasks\n    2. Move to background and exit\n    3. Stay";
        assert_eq!(dialog_choice(first), Some('1'));
        let third = " > 1. Stay\n   2. Move to background and exit\n   3. Exit and stop tasks";
        assert_eq!(dialog_choice(third), Some('3'));
        assert_eq!(
            dialog_choice("\u{276f} /exit\n  bypass permissions on"),
            None
        );
    }

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn a_resumed_claude_keeps_the_model_permission_and_dropped_tools_flags_and_drops_the_brief() {
        let a = argv(&[
            "claude",
            "--model",
            "opus",
            "--disallowedTools",
            "Workflow,ScheduleWakeup",
            "--permission-mode",
            "bypassPermissions",
            "/one-shot do --model it",
        ]);
        assert_eq!(carry_flags(&a), "--model opus --disallowedTools Workflow,ScheduleWakeup --permission-mode bypassPermissions ");
        let b = argv(&["claude", "--dangerously-skip-permissions", "--model=sonnet"]);
        assert_eq!(
            carry_flags(&b),
            "--dangerously-skip-permissions --model sonnet "
        );
        assert_eq!(carry_flags(&argv(&["claude"])), "");
        // The hand window's file stays; a lane sandbox's inline JSON was built for that one start.
        let hand = argv(&["claude", "--settings", "/d/hand.json", "-r", "sid-1"]);
        assert_eq!(carry_flags(&hand), "--settings /d/hand.json ");
        let hand = argv(&["claude", "--settings=/d/hand.json"]);
        assert_eq!(carry_flags(&hand), "--settings /d/hand.json ");
        let lane = argv(&[
            "claude",
            "--settings",
            "{\"sandbox\":{}}",
            "--model",
            "opus",
        ]);
        assert_eq!(carry_flags(&lane), "--model opus ");
        assert_eq!(carry_flags(&argv(&["claude", "--model"])), "");
    }

    #[test]
    fn a_wait_on_github_is_remote_a_gate_suite_or_unity_run_is_local_anything_else_is_other() {
        for c in [
            "gh-run-wait 123 Release",
            "/home/u/.local/bin/gh-run-wait 123",
            "gh run watch 123 --exit-status",
            "gh pr checks 9 --watch --interval 60",
            "until gh pr checks 9 | grep -q pass; do sleep 60; done",
            "until gh\u{3000}pr checks 9; do sleep 5; done",
            "until gh\u{a0}pr checks 9; do sleep 5",
            "while ! gh run view 1 --json status | grep -q completed; do sleep 30; done",
        ] {
            assert_eq!(shell_kind(c), Kind::Remote, "{c}");
        }
        for c in [
            "scripts/test/ci-gate.sh --pr 9",
            "scripts/test/suite.sh --retry",
            "./run.sh EditMode",
            "/opt/Unity/Editor/Unity -projectPath x",
            "unity-editor -batchmode -quit",
            "until scripts/test/ci-gate.sh; do sleep 5; done",
            "gh run watch 1 && scripts/test/suite.sh",
        ] {
            assert_eq!(shell_kind(c), Kind::Local, "{c}");
        }
        for c in [
            "npm run dev",
            "tail -f build.log",
            "sleep 600",
            "gh run list",
            "gh pr checks 9",
            "scripts/test/rerun.sh",
            "vi gh-run-waiter",
            "gh  runwatch",
            "until gh pr checks 9; sleep 5",
        ] {
            assert_eq!(shell_kind(c), Kind::Other, "{c}");
        }
    }

    fn shells(rows: &[(&str, &str)]) -> Vec<Shell> {
        rows.iter()
            .map(|(p, c)| Shell {
                pid: p.to_string(),
                cmd: c.to_string(),
            })
            .collect()
    }

    #[test]
    fn stopping_shells_is_refused_for_a_local_run_first_then_for_anything_not_a_remote_wait() {
        let waits = shells(&[
            ("41", "gh run watch 1"),
            ("42", "until gh pr checks 9; do sleep 60; done"),
        ]);
        assert_eq!(shells_refusal(&waits), None);
        assert_eq!(shells_refusal(&[]), None);
        let local = shells(&[
            ("41", "tail -f x.log"),
            ("42", "scripts/test/ci-gate.sh --pr 9"),
        ]);
        assert_eq!(
            shells_refusal(&local).unwrap(),
            "a local gate or suite is running (42: scripts/test/ci-gate.sh --pr 9); stopping it throws the run away, so park it once the run ends"
        );
        let other = shells(&[("41", "gh run watch 1"), ("43", "npm run dev ")]);
        assert_eq!(
            shells_refusal(&other).unwrap(),
            "a background shell is not a remote wait (43: npm run dev); park it once it ends"
        );
    }

    #[test]
    fn park_refuses_on_the_sessions_state_alone() {
        assert_eq!(
            hold_refusal("park", "busy", false).unwrap(),
            "busy mid-turn; park it once the turn ends"
        );
        assert!(hold_refusal("park", "waiting", true)
            .unwrap()
            .contains("permission or question dialog"));
        assert_eq!(hold_refusal("park", "shell", false).unwrap(), "background shells are running; park it once they finish, or pass --stop-shells to stop them");
        assert_eq!(hold_refusal("park", "shell", true), None);
        assert_eq!(hold_refusal("park", "idle", false), None);
        assert!(hold_refusal("park", "compacting", false)
            .unwrap()
            .contains("unknown session status 'compacting'"));
    }

    #[test]
    fn the_resume_is_told_it_was_parked_and_to_re_check_its_wait_on_the_account_named() {
        let p = resume_prompt("park", "main", "alt", "idle", "", "");
        assert!(p.contains("This session was parked to save Claude usage"));
        assert!(p.contains("resumed on the alt account"));
        assert!(p.contains("re-check it before you carry on"));
        assert!(!p.contains("Parking stopped"));
        assert!(resume_prompt("park", "main", "alt", "shell", "", "")
            .contains("Parking stopped your background waits"));
        assert!(resume_prompt("move", "main", "alt", "idle", "", "")
            .contains("moved from the main Claude account to alt"));
        assert!(!resume_prompt("move", "main", "alt", "idle", "", "")
            .contains("The move stopped your background shells"));
        assert!(resume_prompt("move", "main", "alt", "shell", "", "")
            .contains("The move stopped your background shells: restart any you still need."));
        let lazer = resume_prompt("move", GATEWAY_FROM, "alt", "shell", "", "");
        assert!(lazer
            .contains("from the Lazer gateway to alt, because the gateway refused it on budget"));
        assert!(lazer.contains("restart any you still need"));
    }

    #[test]
    fn a_pr_park_is_told_what_woke_it() {
        let p = |e| resume_prompt("pr", "main", "alt", "idle", "acme/w#3", e);
        assert!(p("").contains("waiting on acme/w#3: its claude exited"));
        assert!(p("merged").contains("Your PR acme/w#3 merged: settle"));
        assert!(p("red").contains("Your PR acme/w#3 is red: fix-ci on it."));
        assert!(p("closed").contains("closed without a merge"));
        assert!(p("").contains("Re-read acme/w#3's checks"));
        assert!(
            resume_prompt("pr", "main", "alt", "idle", "", "").contains("Re-read that PR's checks")
        );
        assert!(resume_prompt("human", "main", "alt", "idle", "", "")
            .contains("by the human (the hub's Park)"));
        assert!(resume_prompt("budget", "m", "a", "idle", "", "").contains("budget checkpoint"));
    }

    #[test]
    fn the_resume_command_cds_for_a_shell_and_carries_the_launch_env_for_a_pane_claude() {
        let mut r = Resume {
            direct: false,
            cwd: "/w t",
            to: "",
            base: "claude --resume s1",
            prompt: "hi there",
            token: "",
            launch_env: "AGENT_QUEUE_ITEM=fix-menu ",
        };
        assert_eq!(
            resume_cmd(&r),
            "cd /w\\ t && env -u CLAUDE_CONFIG_DIR claude --resume s1 hi\\ there"
        );
        r.direct = true;
        r.cwd = "/w";
        r.to = "/a";
        r.prompt = "hi";
        assert_eq!(
            resume_cmd(&r),
            "CLAUDE_CONFIG_DIR=/a AGENT_QUEUE_ITEM=fix-menu claude --resume s1 hi"
        );
        r.token = "CLAUDE_CODE_OAUTH_TOKEN=\"$(claude-acct token /a)\" ";
        assert!(resume_cmd(&r).ends_with(
            "CLAUDE_CODE_OAUTH_TOKEN=\"$(claude-acct token /a)\" claude --resume s1 hi"
        ));
        // The token follows the launch env, so its `env -u CLAUDE_CODE_OAUTH_TOKEN` does not drop it.
        r.launch_env = "env -u CLAUDE_CODE_OAUTH_TOKEN ";
        let cmd = resume_cmd(&r);
        let unset = cmd.find("-u CLAUDE_CODE_OAUTH_TOKEN").unwrap();
        assert!(
            cmd.rfind("CLAUDE_CODE_OAUTH_TOKEN=").unwrap() > unset,
            "{cmd}"
        );
    }

    #[test]
    fn a_target_is_a_session_a_window_or_a_pane_on_a_named_server_or_none() {
        let t = |s: &str, ses: &str, win: &str, pane: &str, srv: &str| {
            assert_eq!(
                split_target(s),
                Some(Target {
                    server: srv.into(),
                    session: ses.into(),
                    window: win.into(),
                    pane: pane.into()
                }),
                "{s}"
            );
        };
        t("s1", "s1", "", "", "");
        t("hub/dotfiles:2", "dotfiles", "2", "", "hub");
        t("%12", "", "", "%12", "");
        t("lab/%3", "", "", "%3", "lab");
        for bad in [
            "", "/s", "a/", "a/b/c", "%", "%x", "s:", ":w", "s:a:b", "%1:2",
        ] {
            assert_eq!(split_target(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn park_and_move_read_their_flags() {
        let a = parse_args(
            "park",
            &argv(&[
                "s1",
                "--why",
                "pr",
                "--pr",
                "acme/w#3",
                "--for",
                "x-1",
                "--stop-shells",
                "--cancel-ci",
                "--dry-run",
                "--server",
                "lab",
            ]),
        )
        .unwrap();
        assert_eq!(
            a,
            Args {
                what: "s1".into(),
                server: "lab".into(),
                dry: true,
                stop: true,
                to_name: String::new(),
                reason: "pr".into(),
                for_item: "x-1".into(),
                pr: "acme/w#3".into(),
                cancel_ci: true
            }
        );
    }

    #[test]
    fn park_and_move_refuse_a_bad_command_line_in_the_words_bash_used() {
        let err = |v: &str, w: &[&str]| parse_args(v, &argv(w)).unwrap_err();
        assert_eq!(
            err("park", &[]),
            "claude-acct: park: name the tmux session, window or pane to park"
        );
        assert_eq!(
            err("move", &["a", "b"]),
            "claude-acct: move: one session at a time"
        );
        assert_eq!(
            err("park", &["--x"]),
            "claude-acct: park: unknown flag '--x'"
        );
        assert_eq!(
            err("park", &["--server"]),
            "claude-acct: park: --server needs a value"
        );
        assert_eq!(
            err("park", &["--to", "x"]),
            "claude-acct: park: --to is for move"
        );
        assert_eq!(
            err("move", &["--to"]),
            "claude-acct: move: --to needs an account name"
        );
        assert_eq!(
            err("move", &["--why", "x"]),
            "claude-acct: move: --why is for park"
        );
        assert_eq!(
            err("park", &["--why", "Bad"]),
            "claude-acct: park: --why needs a lowercase word"
        );
        assert_eq!(
            err("park", &["--pr", "a/b"]),
            "claude-acct: park: --pr needs <owner>/<repo>#<N>"
        );
        assert_eq!(
            parse_args("move", &argv(&["s", "--to", "alt"]))
                .unwrap()
                .to_name,
            "alt"
        );
    }

    #[test]
    fn move_reads_the_command_line_in_its_own_words_and_refuses_parks_flags() {
        let err = |v: &str, w: &[&str]| parse_args(v, &argv(w)).unwrap_err();
        assert_eq!(
            err("move", &[]),
            "claude-acct: move: name the tmux session, window or pane to move"
        );
        assert_eq!(
            err("move", &["a", "--force"]),
            "claude-acct: move: unknown flag '--force'"
        );
        assert_eq!(
            err("move", &["a", "--server"]),
            "claude-acct: move: --server needs a value"
        );
        assert_eq!(
            err("move", &["a", "--pr", "o/r#1"]),
            "claude-acct: move: --pr is for park"
        );
        assert_eq!(
            err("park", &["a", "--why", "pr", "--pr", "o/r"]),
            "claude-acct: park: --pr needs <owner>/<repo>#<N>"
        );
        assert_eq!(
            err("park", &["a", "--for", "two words"]),
            "claude-acct: park: --for needs a lowercase word"
        );
    }
}
