//! unpark: resume a parked session in its pane on an account with room, then delete its ledger.
//! A failure keeps the ledger, so `claude-acct unpark` can try again. A move ends here too.

use super::ci;
use super::refuse;
use super::sys::{self, Env, Lock};
use super::text::{resume_cmd, resume_prompt, split_target, Dest, Resume, GATEWAY_FROM};
use crate::acct::accounts::Ctx;
use crate::acct::{link, token};
use crate::queue;
use agent_core::parked::{self, Parked};
use agent_core::paths::base_name;
use fleet_base::json::{self, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// The tmux session a ledger is filed under (a window key is `session:%pane`).
fn ledger_session(file: &Path, text: &str) -> String {
    match parked::get(text, "session") {
        "" => base_name(file).split(':').next().unwrap_or("").to_string(),
        s => s.to_string(),
    }
}

/// The ledger an unpark or move is working on, for the drops below.
struct Ledger<'a> {
    verb: &'a str,
    what: &'a str,
    file: &'a Path,
    p: &'a Parked,
}

/// Delete a ledger nothing can resume, saying why with its resume command, and page and audit it
/// (`record`). 0 for unpark, 1 for move, whose session went nowhere.
fn drop_ledger(l: &Ledger, lock: &mut Lock, why: &str, note: &str) -> i32 {
    parked::remove(l.file);
    lock.release();
    eprintln!(
        "claude-acct: {} {}: {why}; dropped {} (it was: {})",
        l.verb,
        l.what,
        l.file.display(),
        l.p.resume
    );
    sys::record(l.what, &format!("dropped: {note}"), None, "");
    i32::from(l.verb == "move")
}

/// A ledger whose worktree or tmux session is gone is dropped or refused; its exit code, or none
/// while there is something to resume into.
fn gone(l: &Ledger, lock: &mut Lock) -> Option<i32> {
    if !Path::new(&l.p.cwd).is_dir() {
        return Some(drop_gone(l, lock));
    }
    (!agent_core::tmux::has_session(&l.p.server, &l.p.tmux_session, fleet_base::status))
        .then(|| session_gone(l, lock))
}

/// The ledger of a worktree that is gone is dropped: claude finds a session by its folder, so
/// nothing can resume it, and the ledger would only fail every later unpark. Checked before tmux,
/// since the worktree and its tmux session usually go together (wt done). The message carries the
/// session id and resume command, so an unmounted folder is not a loss.
fn drop_gone(l: &Ledger, lock: &mut Lock) -> i32 {
    let p = l.p;
    let (srv, pane) = (p.server.as_str(), p.pane.as_str());
    if p.direct
        && agent_core::tmux::has_session(srv, &p.tmux_session, fleet_base::status)
        && sys::tmux_read(srv, &["display-message", "-p", "-t", pane, "#{pane_dead}"]).as_deref()
            == Some("1")
    {
        sys::tmux_do(srv, &["kill-pane", "-t", pane]);
    }
    let why = format!(
        "its worktree {} is gone, so session {} cannot resume",
        p.cwd, p.session_id
    );
    let note = format!(
        "worktree {} is gone; session {}, {}",
        p.cwd, p.session_id, p.resume
    );
    drop_ledger(l, lock, &why, &note)
}

/// Its tmux session is gone. One that ended while parked whose item has left running (reap settled
/// it, a later start took it, or its PR or ask owns it) has nothing left that resumes it: kept, its
/// ledger failed every dispatch pass's unpark (ar-8403), so it is dropped, its page and audit line
/// carrying the resume command. An item still running, none, or one the queue cannot read keeps
/// the ledger and refuses.
fn session_gone(l: &Ledger, lock: &mut Lock) -> i32 {
    let p = l.p;
    let state = if p.item.is_empty() {
        String::new()
    } else {
        json::parse(&queue::TOOL.call(&["show", &p.item, "--json"]).run().out)
            .and_then(|v| v.get("state").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default()
    };
    if state.is_empty() || state == "running" {
        let by_hand = format!("resume it by hand in {} with {}", p.cwd, p.resume);
        return refuse(
            l.verb,
            l.what,
            &format!(
                "its tmux session is gone from server {}; {by_hand}",
                p.server
            ),
        );
    }
    let why = format!(
        "its tmux session is gone from server {} and its item {} is {state}, so nothing resumes session {}",
        p.server, p.item, p.session_id
    );
    let note = format!(
        "tmux session gone, item {} {state}; session {}, {}",
        p.item, p.session_id, p.resume
    );
    drop_ledger(l, lock, &why, &note)
}

/// A server restart: pane ids restart with it, and resuming into a stale id would reach a live
/// window (ar-2679, [`parked::made_after`]; fleet-sessions' parked_lines reads the same test). The
/// refusal, or none.
fn pane_gone(p: &Parked) -> Option<String> {
    let by_hand = format!("resume it by hand in {} with {}", p.cwd, p.resume);
    let created = sys::tmux_read(
        &p.server,
        &["display-message", "-p", "-t", &p.pane, "#{session_created}"],
    );
    let Some(created) = created else {
        return Some(format!(
            "its pane {} is gone from session {} since the server restarted; {by_hand}",
            p.pane, p.tmux_session
        ));
    };
    parked::made_after(&created, p.parked).then(|| {
        format!(
            "its tmux session was made after the park, so pane {} is not the parked one; {by_hand}",
            p.pane
        )
    })
}

/// Type the resume into the pane: respawn it when claude was its own process, else into its shell.
fn type_resume(
    env: &Env,
    verb: &str,
    what: &str,
    file: &Path,
    p: &Parked,
    cmd: &str,
) -> Result<(), i32> {
    let (srv, pane) = (p.server.as_str(), p.pane.as_str());
    if p.direct {
        if !sys::tmux_do(srv, &["respawn-pane", "-t", pane, "-c", &p.cwd, cmd]) {
            return Err(refuse(
                verb,
                what,
                "respawn-pane failed; the pane is held open, dead",
            ));
        }
        sys::tmux_do(
            srv,
            &["set-option", "-p", "-u", "-t", pane, "remain-on-exit"],
        );
        return Ok(());
    }
    if !sys::leave_mode(&env.libs(), srv, pane) {
        return Err(refuse(
            verb,
            what,
            &format!(
                "pane {pane} is in a tmux mode that did not close, or its mode cannot be read; typed nothing ({} is kept)",
                file.display()
            ),
        ));
    }
    sys::tmux_do(srv, &["send-keys", "-t", pane, "-l", cmd]);
    sys::tmux_do(srv, &["send-keys", "-t", pane, "Enter"]);
    Ok(())
}

/// The item of a session that was on the gateway bills this account now; left as the gateway
/// harness it would keep a max_live slot.
fn rebill(sid: &str, name: &str) {
    let Some(item) = sys::live_item(sid) else {
        return;
    };
    let account = format!("account={name}");
    let set = queue::TOOL.call(&["set", &item, "agent=claude", &account]);
    if set.run().rc != 0 {
        eprintln!("claude-acct: {item} still reads as on the gateway: agent-queue set failed");
    }
}

/// Resume the parked session in its pane, on `given` or else the account `best` names now, await
/// it, then delete the ledger. 0 when it resumed (or a gone worktree dropped an unpark's ledger).
pub fn unpark_ledger(
    c: &Ctx,
    env: &Env,
    verb: &str,
    file: &Path,
    lock: &mut Lock,
    given: Option<&Dest>,
    event: &str,
) -> i32 {
    let what = base_name(file);
    let p = match read_ledger(verb, &what, file) {
        Ok(p) => p,
        Err(code) => return code,
    };
    let l = Ledger {
        verb,
        what: &what,
        file,
        p: &p,
    };
    if let Some(code) = gone(&l, lock) {
        return code;
    }
    let d = given
        .cloned()
        .or_else(|| sys::best_dest(c))
        .unwrap_or_else(|| Dest {
            name: c.name_of(""),
            note: "no usage data".into(),
            ..Dest::default()
        });
    if let Some(why) = pane_gone(&p) {
        return refuse(verb, &what, &why);
    }
    if let Some(msg) = live_claude(env, &p, &what, file) {
        return refuse(verb, &what, &msg);
    }
    let cmd = resume_line(c, env, &p, &d, event);
    link::link(c);
    if let Err(code) = type_resume(env, verb, &what, file, &p, &cmd) {
        return code;
    }
    let (srv, pane, sid, old) = (
        p.server.as_str(),
        p.pane.as_str(),
        p.session_id.as_str(),
        p.pid.as_str(),
    );
    let awaited = format!("session {sid} to register on {}", d.name);
    if !sys::poll_until(env, &awaited, || {
        sys::resumed_or_trusted(env, srv, pane, sid, old, &d.dir)
    }) {
        return refuse(
            verb,
            &what,
            &format!(
                "resume did not register; look at the pane ({} is kept for claude-acct unpark)",
                file.display()
            ),
        );
    }
    parked::remove(file);
    lock.release();
    if p.from == GATEWAY_FROM {
        rebill(sid, &d.name);
    }
    say_resumed(c, env, verb, &what, &p, &d);
    0
}

/// The line typed into the pane: the resume under the account `d`, with its token and launch env.
fn resume_line(c: &Ctx, env: &Env, p: &Parked, d: &Dest, event: &str) -> String {
    let why = if p.why.is_empty() {
        "park"
    } else {
        p.why.as_str()
    };
    let prompt = resume_prompt(why, &c.name_of(&p.from), &d.name, &p.status, &p.pr, event);
    let launch = if p.direct {
        sys::launch_env(env, &p.cwd, &p.item)
    } else {
        String::new()
    };
    resume_cmd(&Resume {
        direct: p.direct,
        cwd: &p.cwd,
        to: &d.dir,
        base: &p.resume,
        prompt: &prompt,
        token: &token::token_prefix_text(c, &d.dir),
        launch_env: &launch,
    })
}

/// The parked record a ledger file holds, or the refusal's exit code.
fn read_ledger(verb: &str, what: &str, file: &Path) -> Result<Parked, i32> {
    if !file.is_file() {
        return Err(refuse(
            verb,
            what,
            &format!("not parked: no {}", file.display()),
        ));
    }
    let text = fs::read_to_string(file).unwrap_or_default();
    parked::parse(what, &text)
        .filter(|p| {
            ![&p.server, &p.pane, &p.session_id, &p.cwd, &p.resume]
                .iter()
                .any(|v| v.is_empty())
        })
        .ok_or_else(|| {
            refuse(
                verb,
                what,
                &format!("{} is missing a field", file.display()),
            )
        })
}

/// The refusal when a claude is already live where the ledger's session would resume.
fn live_claude(env: &Env, p: &Parked, what: &str, file: &Path) -> Option<String> {
    // A session ledger owns the session's panes; a window ledger only its own pane, since the rest
    // of a shared session runs other claudes.
    let scope = if what.contains(':') {
        p.pane.as_str()
    } else {
        ""
    };
    if sys::find_claude(env, &p.server, &p.tmux_session, "", scope).is_empty() {
        return None;
    }
    let at = if scope.is_empty() { "its panes" } else { scope };
    Some(format!(
        "a claude is already live in {at}; delete {} if it is this session",
        file.display()
    ))
}

/// Print and record the resume: a move says where it went, an unpark the account and its note.
fn say_resumed(c: &Ctx, env: &Env, verb: &str, what: &str, p: &Parked, d: &Dest) {
    let (sid, old) = (p.session_id.as_str(), p.pid.as_str());
    let (pid, status) = sys::resumed(env, sid, old, &d.dir).unwrap_or_default();
    if verb == "move" {
        println!(
            "claude-acct: moved {what} to {}: claude {pid}, {status}",
            d.name
        );
        sys::record(
            what,
            &format!("moved from {} to {}", c.name_of(&p.from), d.name),
            Some("unparked"),
            sid,
        );
    } else {
        println!(
            "claude-acct: unparked {what} on {} ({}): claude {pid}, {status}",
            d.name, d.note
        );
        sys::record(
            what,
            &format!("unparked on {}", d.name),
            Some("unparked"),
            sid,
        );
    }
}

/// The window ledgers of that session whose pane is in that window now (by index or name; the
/// window its ledger recorded when the pane is gone).
fn window_ledgers(env: &Env, session: &str, window: &str) -> Vec<PathBuf> {
    ci::ledgers(&env.parked)
        .into_iter()
        .filter(|f| base_name(f).starts_with(&format!("{session}:")))
        .filter(|f| {
            let text = fs::read_to_string(f).unwrap_or_default();
            let cur = sys::tmux_read(
                parked::get(&text, "server"),
                &[
                    "display-message",
                    "-p",
                    "-t",
                    parked::get(&text, "pane"),
                    "#{window_index} #{window_name}",
                ],
            )
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{} ",
                    parked::get(&text, "target")
                        .rsplit(':')
                        .next()
                        .unwrap_or("")
                )
            });
            let (idx, name) = cur.split_once(' ').unwrap_or((&cur, ""));
            idx == window || name == window
        })
        .collect()
}

/// One wake from the budget for `k`: a fault (the budget unreadable or unrecorded) is said, sets
/// `rc`, and wakes nobody, as no room does.
fn took(env: &Env, k: &str, rc: &mut i32) -> bool {
    sys::wake(env).take("unpark", k).unwrap_or_else(|e| {
        eprintln!("claude-acct: unpark: {e}");
        *rc = 1;
        false
    })
}

/// The line for the `left` that stay parked: the budget and when to try again, or why there is none.
fn say_left(env: &Env, left: usize) {
    if left == 0 {
        return;
    }
    match sys::wake(env).words() {
        Ok(b) => println!("claude-acct: unpark: {left} stay parked: {b}, none while fleet-assess reads HOLD; run unpark --all again then"),
        Err(e) => println!("claude-acct: unpark: {left} stay parked: the wake budget is unreadable: {e}"),
    }
}

/// `unpark --all`: every ledger this verb owns (why=park), taken from the shared wake budget; a
/// pr park or another owner's is left to it.
fn unpark_all(c: &Ctx, env: &Env) -> i32 {
    let (mut rc, mut n, mut left, mut refused) = (0, 0usize, 0, false);
    let mut owned = Vec::new();
    let mut lock = Lock::default();
    for f in ci::ledgers(&env.parked) {
        n += 1;
        let (k, text) = (base_name(&f), fs::read_to_string(&f).unwrap_or_default());
        let owner = match parked::get(&text, "why") {
            "" | "park" => None,
            "pr" => Some(format!(
                "{k} (pr {}: fleet-dispatch resumes it on its merge or red)",
                parked::get(&text, "pr")
            )),
            other => Some(format!("{k} ({other}: claude-acct unpark {k})")),
        };
        if let Some(o) = owner {
            owned.push(o);
            continue;
        }
        // A bulk walk's later items would read the same HOLD or spent batch: skip their lock wait.
        if refused {
            left += 1;
            continue;
        }
        if let Err(m) = lock.take(env, &ledger_session(&f, &text)) {
            refuse("unpark", &k, &m);
            rc = 1;
            continue;
        }
        // An unpark that held the lock may have resumed this one already.
        if !f.is_file() {
            lock.release();
            n -= 1;
            continue;
        }
        if took(env, &k, &mut rc) {
            if unpark_ledger(c, env, "unpark", &f, &mut lock, None, "") != 0 {
                rc = 1;
            }
        } else {
            refused = true;
            left += 1;
        }
        lock.release();
    }
    if n == 0 {
        println!("claude-acct: unpark: nothing is parked");
    }
    for o in &owned {
        println!("claude-acct: unpark: left to its owner: {o}");
    }
    say_left(env, left);
    rc
}

/// `unpark <target> [--event merged|closed|red]` or `--all`. The target names its ledger: a
/// session, `session:window` (the window its pane is in now), or a pane id, which matches the
/// ledger that holds that pane.
pub fn cmd_unpark(c: &Ctx, args: &[String]) -> i32 {
    let env = Env::new(c);
    let usage = |m: &str| {
        eprintln!("claude-acct: unpark: {m}");
        2
    };
    match args.first().map(String::as_str) {
        None | Some("") => return usage("name the tmux session, or --all"),
        Some("--all") if args.len() == 1 => return unpark_all(c, &env),
        Some("--all") => return usage("--all takes no session"),
        Some(f) if f.starts_with('-') => return usage(&format!("unknown flag '{f}'")),
        _ => {}
    }
    // --event is fleet-dispatch's (unpark_pr_waits): what woke a why=pr park, which its resume
    // prompt names.
    let mut args = args.to_vec();
    let mut event = String::new();
    if args.get(1).map(String::as_str) == Some("--event") {
        match args.get(2).map(String::as_str) {
            Some(e @ ("merged" | "closed" | "red")) => event = e.into(),
            _ => return usage("--event is merged, closed or red"),
        }
        args.truncate(1);
    }
    if args.len() != 1 {
        return usage("one session at a time");
    }
    let Some(t) = split_target(&args[0]) else {
        return usage(&format!(
            "'{}' is not [server/]session[:window] or a pane id",
            args[0]
        ));
    };
    match ledger_file(&env, &args[0], &t) {
        Err(code) => code,
        Ok(f) => {
            let mut lock = Lock::default();
            if f.is_file() {
                let session = ledger_session(&f, &fs::read_to_string(&f).unwrap_or_default());
                if let Err(m) = lock.take(&env, &session) {
                    let label = if t.pane.is_empty() {
                        t.session.as_str()
                    } else {
                        args[0].as_str()
                    };
                    return refuse("unpark", label, &m);
                }
            }
            unpark_ledger(c, &env, "unpark", &f, &mut lock, None, &event)
        }
    }
}

/// The one ledger that holds the pane (on the server, when one is named), or the refusal's code.
fn pane_ledger(env: &Env, arg: &str, t: &super::text::Target) -> Result<String, i32> {
    let mut hits = Vec::new();
    for f in ci::ledgers(&env.parked) {
        let text = fs::read_to_string(&f).unwrap_or_default();
        if parked::get(&text, "pane") != t.pane
            || (!t.server.is_empty() && parked::get(&text, "server") != t.server)
        {
            continue;
        }
        hits.push(base_name(&f));
        if hits.len() > 1 {
            return Err(refuse(
                "unpark",
                arg,
                "more than one ledger holds that pane; name its ledger (session:%pane)",
            ));
        }
    }
    let Some(first) = hits.pop() else {
        return Err(refuse(
            "unpark",
            arg,
            "not parked: no ledger holds that pane",
        ));
    };
    Ok(first)
}

/// The ledger file the target names, or the exit code of the refusal.
fn ledger_file(env: &Env, arg: &str, t: &super::text::Target) -> Result<PathBuf, i32> {
    let mut session = t.session.clone();
    let mut win = t.window.clone();
    if !t.pane.is_empty() {
        session = pane_ledger(env, arg, t)?;
        win.clear();
    }
    let mut f = env.parked.join(if win.is_empty() {
        session.clone()
    } else {
        format!("{session}:{win}")
    });
    if !win.is_empty() && !f.is_file() {
        // A window is named by where its pane is now, not by the index its ledger was written under.
        let hits = window_ledgers(env, &session, &win);
        if hits.len() > 1 {
            return Err(refuse(
                "unpark",
                arg,
                "more than one ledger holds that window; unpark it by pane id",
            ));
        }
        if let Some(h) = hits.into_iter().next() {
            f = h;
        }
    }
    let held = fs::read_to_string(&f).ok();
    match held {
        Some(text) if !t.server.is_empty() && parked::get(&text, "server") != t.server => {
            Err(refuse(
                "unpark",
                arg,
                &format!(
                    "parked on server {}, not {}",
                    parked::get(&text, "server"),
                    t.server
                ),
            ))
        }
        _ => Ok(f),
    }
}

/// `trust <server> <pane> <ready text>`: for a launcher that started a claude in a fresh folder
/// (fleet-dispatch start), wait for it, answering the trust prompt once.
pub fn cmd_trust(c: &Ctx, args: &[String]) -> i32 {
    let [server, pane, text] = args else {
        eprintln!("usage: claude-acct trust <server> <pane> <ready text>");
        return 2;
    };
    let env = Env::new(c);
    let what = format!("claude in {server} {pane} to show \"{text}\"");
    i32::from(!sys::poll_until(&env, &what, || {
        sys::ready_or_trusted(&env, server, pane, text)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::{write, Scratch};
    use std::time::Duration;

    #[test]
    fn a_pane_made_after_the_park_is_not_the_parked_one() {
        let p = Parked {
            server: "srv".into(),
            pane: "%3".into(),
            parked: 1000,
            ..Parked::default()
        };
        let script = Script::new();
        script.ok("display-message", "900\n");
        script.ok("display-message", "1100\n");
        script.on("display-message", 1, "", "no such pane");
        assert_eq!(pane_gone(&p), None);
        let why = pane_gone(&p).unwrap();
        assert!(why.contains("made after the park"), "{why}");
        let why = pane_gone(&p).unwrap();
        assert!(why.contains("pane %3 is gone"), "{why}");
    }

    #[test]
    fn a_pane_names_the_one_ledger_that_holds_it_on_its_server() {
        let s = Scratch::new("pane-ledger");
        let env = Env {
            proc: s.0.join("proc"),
            registry: s.0.join("sessions"),
            parked: s.0.join("parked"),
            home: s.0.clone(),
            local: s.0.clone(),
            poll: Duration::from_millis(1),
            timeout: 1,
            wt_root: s.0.clone(),
        };
        let find = |target: &str| pane_ledger(&env, target, &split_target(target).unwrap());
        write(&env.parked.join("w:%3"), "server=a\npane=%3\n");
        assert_eq!(find("%3"), Ok("w:%3".into()));
        assert_eq!(find("a/%3"), Ok("w:%3".into()));
        assert_eq!(find("b/%3"), Err(1));
        assert_eq!(find("%4"), Err(1));
        // The same pane id on two servers needs the server named.
        write(&env.parked.join("x:%3"), "server=b\npane=%3\n");
        assert_eq!(find("%3"), Err(1));
        assert_eq!(find("b/%3"), Ok("x:%3".into()));
    }
}
