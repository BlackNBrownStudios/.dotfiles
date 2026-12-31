//! tmx scratch: one big Claude popup to paste into (Prefix+A), on hub's `scratch` session. `send`
//! (Prefix+F inside it) hands its conversation to a session of its own on lab: the scratch's
//! Claude exits, fleet-dispatch resumes the same conversation there, and the handoff file tells
//! the popup's `open` where to go once it closes.

use super::{land, tm};
use fleet_base::var_or;
use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Conf {
    server: String,
    session: String,
    to: String,
    cmd: String,
    handoff: PathBuf,
    /// mechanism: a guard on the wait for the scratch's Claude to exit after its pane is replaced.
    exit_secs: String,
}

fn conf() -> Conf {
    Conf {
        server: var_or("SCRATCH_SERVER", "hub"),
        session: var_or("SCRATCH_SESSION", "scratch"),
        to: var_or("SCRATCH_TO", "lab"),
        cmd: var_or("SCRATCH_CMD", "claude-acct run"),
        handoff: fleet_base::env_set("SCRATCH_HANDOFF")
            .map(PathBuf::from)
            .unwrap_or_else(|| tm::state("scratch-handoff")),
        exit_secs: var_or("SCRATCH_EXIT_TIMEOUT", "10"),
    }
}

fn fail(msg: &str) -> i32 {
    eprintln!("tmx scratch: {msg}");
    1
}

/// open [dir]: attach the scratch (made in `dir` when new); once it closes on a send, go there.
fn open(dir: &str) -> i32 {
    let c = conf();
    let home = fleet_base::var("HOME");
    let dir = if !dir.is_empty() && std::path::Path::new(dir).is_dir() {
        dir
    } else {
        &home
    };
    let _ = std::fs::remove_file(&c.handoff);
    let mut t = Command::new("tmux");
    t.args([
        "-L",
        &c.server,
        "new-session",
        "-A",
        "-s",
        &c.session,
        "-c",
        dir,
        &c.cmd,
    ])
    .env_remove("TMUX");
    tm::tty(&mut t);
    let Ok(text) = std::fs::read_to_string(&c.handoff) else {
        return 0;
    };
    let _ = std::fs::remove_file(&c.handoff);
    let mut w = text.split_whitespace();
    match (w.next(), w.next()) {
        (Some(world), Some(sess)) => land::goto(world, sess),
        _ => 0,
    }
}

/// The scratch Claude's session file: the live one whose tmux target is that pane.
fn session_file(c: &Conf, pane: &str) -> Result<Option<(PathBuf, String)>, String> {
    let rows = agent_core::live::rows().map_err(|e| e.to_string())?;
    let (start, end) = (format!("{}:", c.session), format!(".{pane}"));
    Ok(rows.into_iter().find_map(|r| {
        let v = fleet_base::json::parse(&std::fs::read_to_string(&r.file).ok()?)?;
        let t = v.at("tmux").text();
        (t.starts_with(&start) && t.ends_with(&end)).then_some((r.file, r.pid))
    }))
}

/// A lab session name from the conversation's name, else its id; never one already taken.
fn lab_name(c: &Conf, name: &str, id: &str) -> String {
    let n: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let n = n.trim_matches('-');
    let n = if n.is_empty() {
        format!("scratch-{}", id.get(..8).unwrap_or(id))
    } else {
        n.to_string()
    };
    if tm::has(&c.to, &n) {
        return format!("{n}-{}", id.get(..4).unwrap_or(id));
    }
    n
}

/// The scratch's Claude in `pane`: (session id, cwd, name, pid), or why it cannot be sent.
fn scratch_claude(c: &Conf, pane: &str) -> Result<(String, String, String, String), String> {
    let (f, pid) = match session_file(c, pane) {
        Err(e) => {
            return Err(format!(
                "the live sessions do not read ({e}), so the scratch's Claude cannot be found"
            ))
        }
        Ok(None) => return Err("no Claude is running in the scratch".into()),
        Ok(Some(x)) => x,
    };
    let v = std::fs::read_to_string(&f)
        .ok()
        .and_then(|t| fleet_base::json::parse(&t))
        .unwrap_or_default();
    let (id, cwd) = (v.at("sessionId").text(), v.at("cwd").text());
    if id.is_empty() || !std::path::Path::new(&cwd).is_dir() {
        return Err(format!(
            "the scratch's session file has no id or cwd: {}",
            f.display()
        ));
    }
    if v.at("status").text() == "busy" {
        return Err("the scratch is mid-turn; send it once it is idle".into());
    }
    Ok((id, cwd, v.at("name").text(), pid))
}

/// Resume conversation `id` as session `name` on the lab server; false when the start failed.
fn resume_on_lab(c: &Conf, id: &str, cwd: &str, name: &str) -> bool {
    let mut d = Command::new("fleet-dispatch");
    d.args([
        "start",
        "--resume",
        id,
        "--cwd",
        cwd,
        "--server",
        &c.to,
        "--session",
        name,
    ])
    .env("START_ORIGIN", "scratch")
    .stdout(Stdio::null());
    fleet_base::output(&mut d).is_ok_and(|o| o.status.success())
}

/// send: move the scratch's conversation to its own session on lab.
fn send() -> i32 {
    let c = conf();
    let at = format!("={}:", c.session);
    let pane = tm::out(
        &c.server,
        &["display-message", "-p", "-t", &at, "#{pane_id}"],
    );
    let pane = pane.trim();
    if pane.is_empty() {
        return fail(&format!("no {} session on {}", c.session, c.server));
    }
    let (id, cwd, title, pid) = match scratch_claude(&c, pane) {
        Ok(x) => x,
        Err(e) => return fail(&e),
    };
    let name = lab_name(&c, &title, &id);
    // Claude exits when its pane goes; the resume waits for that, so two never hold the conversation.
    let hold = format!("printf 'sending to {}...\\n'; exec cat >/dev/null", c.to);
    tm::ok(&c.server, &["respawn-pane", "-k", "-t", &at, &hold]);
    tm::lines_of(Command::new("timeout").args([
        c.exit_secs.as_str(),
        "tail",
        &format!("--pid={pid}"),
        "-f",
        "/dev/null",
    ]));
    if !resume_on_lab(&c, &id, &cwd, &name) {
        tm::ok(
            &c.server,
            &[
                "respawn-pane",
                "-k",
                "-t",
                &at,
                "-c",
                &cwd,
                &format!("{} --resume {id}", c.cmd),
            ],
        );
        return fail(&format!(
            "send failed, the scratch is back; by hand: claude --resume {id}"
        ));
    }
    if let Some(dir) = c.handoff.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&c.handoff, format!("{} {name}\n", c.to));
    tm::ok(
        &c.server,
        &["kill-session", "-t", &format!("={}", c.session)],
    );
    0
}

/// popup: the scratch in a full-size popup on the terminal typed in last (a desktop key).
fn popup() -> i32 {
    let Some((srv, client, _)) = land::newest_client() else {
        return fail("no tmux client to open the scratch on (tmx client found none)");
    };
    let run = tm::line(&[&tm::own(), "scratch", "open", &fleet_base::var("HOME")]);
    if tm::ok(
        &srv,
        &[
            "display-popup",
            "-c",
            &client,
            "-E",
            "-w",
            "100%",
            "-h",
            "100%",
            &run,
        ],
    ) {
        0
    } else {
        1
    }
}

pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str).unwrap_or("") {
        "open" => open(args.get(1).map(String::as_str).unwrap_or("")),
        "send" => send(),
        "popup" => popup(),
        v => fail(&format!("unknown verb: {v} (open [dir] | send | popup)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn a_lab_name_is_the_conversation_name_made_safe_and_never_taken() {
        let s = Script::new();
        s.on("has-session -t =fix-the-thing", 0, "", "")
            .on("has-session", 1, "", "");
        let c = conf();
        assert_eq!(
            lab_name(&c, "fix the thing", "abcdef123456"),
            "fix-the-thing-abcd"
        );
        assert_eq!(lab_name(&c, "  ", "abcdef123456"), "scratch-abcdef12");
        assert_eq!(lab_name(&c, "ok_name", "a"), "ok_name");
    }

    #[test]
    fn open_goes_where_a_send_handed_off() {
        let (s, d) = (Script::new(), fleet_base::test_util::Scratch::new("sc"));
        let h = d.0.join("handoff");
        s.env("SCRATCH_HANDOFF", &h.display().to_string())
            .env("HOME", &d.0.display().to_string());
        let h2 = h.clone();
        s.effect("new-session -A -s scratch", move |_| {
            std::fs::write(&h2, "lab fix-it\n").unwrap()
        })
        .env("TMUX_SERVERS_DIR", "/nonexistent")
        .env("TMUX", "")
        .env("TEST_TTY", "1")
        .ok("tmux -L lab", "");
        assert_eq!(open(""), 0);
        assert!(!h.exists());
        assert!(
            s.log().iter().any(|l| l == "tmux -L lab attach -t =fix-it"),
            "{:?}",
            s.log()
        );
    }

    #[test]
    fn popup_opens_on_the_newest_client_and_fails_with_none() {
        let s = Script::new();
        s.env("TEST_LIVE", "hub lab")
            .env("HOME", "/h")
            .ok("tmux -L hub list-clients", "100 hub /dev/pts/1 11\n")
            .ok("tmux -L lab list-clients", "300 lab /dev/pts/7 22\n")
            .ok("display-popup", "");
        assert_eq!(popup(), 0);
        assert!(
            s.log()
                .iter()
                .any(|l| l
                    .starts_with("tmux -L lab display-popup -c /dev/pts/7 -E -w 100% -h 100% ")),
            "{:?}",
            s.log()
        );
        let s = Script::new();
        s.env("TEST_LIVE", "").env("HOME", "/h");
        assert_eq!(popup(), 1);
    }
}
