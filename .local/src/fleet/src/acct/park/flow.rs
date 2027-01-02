//! park and move: stop one session's claude with /exit, file its ledger, and for a move resume it
//! on another account in the same pane. Every check reads the pane and the ledger under the lock.

use super::ci::{self, Real};
use super::sys::{self, Env, Found, Lock, Reg};
use super::text::{
    carry_flags, hold_refusal, parse_args, refusal, resume_cmd, resume_prompt, shells_refusal,
    split_target, Args, Dest, Resume, Shell, GATEWAY_FROM,
};
use super::{refuse, unpark};
use crate::acct::accounts::Ctx;
use crate::acct::{core, token};
use agent_core::conf::shell_quote;
use agent_core::parked::{self, Parked};
use std::fs;
use std::path::{Path, PathBuf};

/// What the command line named, then what the tmux server and the registry said of it.
struct Run {
    verb: String,
    a: Args,
    server: String,
    session: String,
    window: String,
    pane_t: String,
    to_dir: String,
    /// The target as typed, then the ledger key.
    what: String,
    key: String,
}

impl Run {
    fn refuse(&self, msg: &str) -> i32 {
        refuse(&self.verb, &self.what, msg)
    }

    fn scoped(&self) -> bool {
        !self.window.is_empty() || !self.pane_t.is_empty()
    }
}

/// The claude's registry entry and account, read.
struct Checked {
    status: String,
    sid: String,
    cwd: String,
    from: String,
    shells: Vec<Shell>,
    dest: Dest,
}

impl Checked {
    fn in_shell(&self) -> bool {
        self.status == "shell"
    }
}

/// How the resume is typed, and the queue item a pane claude's launch line carried.
struct Plan {
    direct: bool,
    base: String,
    item: String,
}

fn resolve(c: &Ctx, env: &Env, verb: &str, a: Args) -> Result<Run, i32> {
    ci::pr_park_ok(&Real(env), verb, &a.reason, &a.pr, a.cancel_ci)?;
    let Some(t) = split_target(&a.what) else {
        eprintln!(
            "claude-acct: {verb}: '{}' is not [server/]session[:window] or a pane id",
            a.what
        );
        return Err(2);
    };
    let mut server = a.server.clone();
    if !t.server.is_empty() {
        if !server.is_empty() && server != t.server {
            eprintln!(
                "claude-acct: {verb}: '{}' names server {}, --server {server}",
                a.what, t.server
            );
            return Err(2);
        }
        server = t.server;
    }
    let to_dir = if a.to_name.is_empty() {
        String::new()
    } else {
        c.dir_of(&a.to_name).map_err(|m| {
            eprintln!("claude-acct: {verb}: {m}");
            2
        })?
    };
    Ok(Run {
        verb: verb.into(),
        server,
        session: t.session,
        window: t.window,
        pane_t: t.pane,
        to_dir,
        what: a.what.clone(),
        key: String::new(),
        a,
    })
}

/// The server, found when --server did not name it, and the session (a pane's), checked to exist.
fn find_server(env: &Env, r: &mut Run) -> Result<(), i32> {
    if r.server.is_empty() {
        let found: Vec<String> = sys::tmux_servers(&env.libs())
            .into_iter()
            .filter(|s| {
                if r.pane_t.is_empty() {
                    agent_core::tmux::has_session(s, &r.session, fleet_base::status)
                } else {
                    sys::pane_session(s, &r.pane_t).is_some()
                }
            })
            .collect();
        match found.len() {
            0 if !r.pane_t.is_empty() => return Err(r.refuse("no tmux server has that pane")),
            0 => return Err(r.refuse("no tmux server has that session")),
            1 => r.server = found[0].clone(),
            _ => return Err(r.refuse(&format!("on servers {}; pass --server", found.join(" ")))),
        }
    }
    if !r.pane_t.is_empty() {
        let s = sys::pane_session(&r.server, &r.pane_t)
            .ok_or_else(|| r.refuse(&format!("no such pane on server {}", r.server)))?;
        r.session = s;
    }
    if !agent_core::tmux::has_session(&r.server, &r.session, fleet_base::status) {
        return Err(r.refuse(&format!("no such session on server {}", r.server)));
    }
    if !r.window.is_empty() && !sys::has_window(&r.server, &r.session, &r.window) {
        return Err(r.refuse(&format!(
            "no window {} in session {} on server {}",
            r.window, r.session, r.server
        )));
    }
    Ok(())
}

/// The one live claude of the target, and the ledger key (the session, or `session:%pane` for a
/// window or pane, which is one claude among others).
fn locate(env: &Env, r: &mut Run) -> Result<Found, i32> {
    let mut hits = sys::find_claude(env, &r.server, &r.session, &r.window, &r.pane_t);
    if hits.is_empty() {
        if !r.scoped() && env.parked.join(&r.session).is_file() {
            return Err(r.refuse(&format!(
                "no live claude in its panes: it is parked (claude-acct unpark {})",
                r.session
            )));
        }
        return Err(r.refuse("no live claude in its panes"));
    }
    if hits.len() > 1 {
        return Err(r.refuse(&if r.scoped() {
            "more than one claude in that window; name the pane".to_string()
        } else {
            format!(
                "more than one claude in its panes; name the window ({}:N) or the pane",
                r.session
            )
        }));
    }
    let f = hits.remove(0);
    let mut key = r.session.clone();
    if r.scoped() {
        if f.window.is_empty() {
            return Err(r.refuse(&format!("cannot read the window index of pane {}", f.pane)));
        }
        // The pane id outlives a renumber; a window index does not.
        key = format!("{}:{}", r.session, f.pane);
    }
    r.what = key.clone();
    r.key = key;
    // Pane ids restart with the tmux server, so a ledger that outlived a reboot can hold the
    // same key: it is another claude's resume, never overwritten.
    let held = env.parked.join(&r.key);
    if r.key != r.session && held.is_file() {
        let text = fs::read_to_string(&held).unwrap_or_default();
        if parked::get(&text, "session_id") != Reg::read(&f.reg).sid {
            return Err(r.refuse(&format!(
                "ledger {} holds another session; unpark it or delete it first",
                held.display()
            )));
        }
    }
    Ok(f)
}

/// Why a park or move may not go ahead, from the claude's status and the account it would go to.
fn why_not(c: &Ctx, r: &Run, ck: &Checked) -> (Option<String>, Dest) {
    if r.verb != "move" {
        let why = hold_refusal("park", &ck.status, r.a.stop).or_else(|| shells_refusal(&ck.shells));
        return (why, Dest::default());
    }
    let chosen = !r.a.to_name.is_empty();
    let dest = if chosen {
        let mut d = sys::named_dest(c, &r.a.to_name).unwrap_or_default();
        d.name = r.a.to_name.clone();
        d.dir = r.to_dir.clone();
        d
    } else {
        sys::best_dest(c).unwrap_or_default()
    };
    (refusal(&ck.status, &ck.from, &dest, r.a.stop, chosen), dest)
}

fn check(c: &Ctx, env: &Env, r: &Run, f: &Found) -> Result<Checked, i32> {
    let reg = Reg::read(&f.reg);
    if reg.sid.is_empty() || !Path::new(&reg.cwd).is_dir() {
        return Err(r.refuse(&format!(
            "its registry entry {} has no session id or cwd",
            f.reg.display()
        )));
    }
    let mut from = core::config_dir_of(&env.proc, &env.home, &f.pid);
    // A claude-lazer pane is on no account. A move puts it on one on purpose; an unpark would do
    // that unasked, so park refuses.
    if !core::gateway_of(&env.proc, &f.pid).is_empty() {
        if r.verb != "move" {
            return Err(r.refuse("it runs on the Lazer gateway, not an account; a resume would put it on one (claude-acct move does that on purpose)"));
        }
        from = GATEWAY_FROM.into();
    }
    let shells = if reg.status == "shell" {
        sys::bg_shells(&env.proc, &f.pid)
    } else {
        Vec::new()
    };
    let mut ck = Checked {
        status: reg.status,
        sid: reg.sid,
        cwd: reg.cwd,
        from,
        shells,
        dest: Dest::default(),
    };
    let (why, dest) = why_not(c, r, &ck);
    ck.dest = dest;
    if let Some(why) = why {
        let code = r.refuse(&why);
        for l in sys::shell_lines(&ck.shells, "  shell ") {
            eprintln!("{l}");
        }
        return Err(code);
    }
    // A plain park (a load hold, an agent) or a pr park takes only a dispatched session, whose
    // claude carries AGENT_QUEUE_ITEM: a hand start is the human's work, and a hold lowers it.
    let own = r.a.reason.is_empty() || r.a.reason == "park" || r.a.reason == "pr";
    if r.verb == "park" && own && sys::item_of(env, &f.pid).is_empty() {
        return Err(r.refuse("it is a hand-started session (its claude has no AGENT_QUEUE_ITEM): a load hold lowers it with agent-hold lower, and a PR wait is a dispatched session's, never parks it; the human parks their own with --why human"));
    }
    Ok(ck)
}

fn argv_of(env: &Env, pid: &str) -> Vec<String> {
    let raw = fs::read(env.proc.join(pid).join("cmdline")).unwrap_or_default();
    let text = String::from_utf8_lossy(&raw);
    text.strip_suffix('\0')
        .unwrap_or(&text)
        .split('\0')
        .map(str::to_string)
        .collect()
}

fn resume_of(c: &Ctx, env: &Env, ck: &Checked, p: &Plan) -> String {
    let prompt = resume_prompt(
        "move",
        &c.name_of(&ck.from),
        &ck.dest.name,
        &ck.status,
        "",
        "",
    );
    let launch = if p.direct {
        sys::launch_env(env, &ck.cwd, &p.item)
    } else {
        String::new()
    };
    resume_cmd(&Resume {
        direct: p.direct,
        cwd: &ck.cwd,
        to: &ck.dest.dir,
        base: &p.base,
        prompt: &prompt,
        token: &token::token_prefix_text(c, &ck.dest.dir),
        launch_env: &launch,
    })
}

/// How the resume goes: whether claude is the pane's own process, its resume line and queue item.
fn plan_of(env: &Env, f: &Found, ck: &Checked) -> Plan {
    let direct = f.pid == f.pane_pid;
    let mut base = format!(
        "claude {}--resume {}",
        carry_flags(&argv_of(env, &f.pid)),
        shell_quote(&ck.sid)
    );
    // A shell that exported these would otherwise keep the resume on the gateway.
    if ck.from == GATEWAY_FROM {
        base = format!("env -u ANTHROPIC_BASE_URL -u ANTHROPIC_AUTH_TOKEN {base}");
    }
    // The queue item a pane claude's launch line carried (fleet-dispatch's), for its respawn.
    let item = if direct {
        sys::item_of(env, &f.pid)
    } else {
        String::new()
    };
    Plan { direct, base, item }
}

/// Decide how the resume goes and print what park or move would do, or does.
fn announce(c: &Ctx, env: &Env, r: &Run, f: &Found, ck: &Checked) -> Plan {
    let plan = plan_of(env, f, ck);
    let direct = plan.direct;
    let head = format!(
        "{} {} ({} {}, claude {}, {})",
        r.verb, r.key, r.server, f.pane, f.pid, ck.status
    );
    if r.verb == "move" {
        println!(
            "claude-acct: {head} from {} to {} ({})",
            c.name_of(&ck.from),
            ck.dest.name,
            ck.dest.note
        );
    } else {
        println!("claude-acct: {head} on {}", c.name_of(&ck.from));
    }
    if direct {
        println!(
            "  claude is the pane's own process: keep the pane on exit, respawn it in {}",
            ck.cwd
        );
    } else {
        println!("  claude runs under the pane's shell: exit it and type the resume there");
    }
    if ck.in_shell() {
        println!("  --stop-shells: answer /exit's dialog with 'Exit and stop tasks', stopping:");
        for l in sys::shell_lines(&ck.shells, "    ") {
            println!("{l}");
        }
    }
    if r.verb == "move" {
        println!("  then: {}", resume_of(c, env, ck, &plan));
    } else {
        let pr = if r.a.pr.is_empty() {
            String::new()
        } else {
            format!(" (why=pr, pr={})", r.a.pr)
        };
        let cancel = if r.a.cancel_ci {
            ", cancel the CI runs of its branch no job has started"
        } else {
            ""
        };
        println!(
            "  then: write {}/{}{pr}{cancel}; claude-acct unpark {} resumes it with {}, on the account with room then",
            env.parked.display(),
            r.key,
            r.key,
            plan.base
        );
    }
    plan
}

/// The ledger a park writes for the claude it is about to stop.
fn ledger_of(r: &Run, f: &Found, ck: &Checked, pl: &Plan) -> Parked {
    Parked {
        session: r.key.clone(),
        tmux_session: r.session.clone(),
        server: r.server.clone(),
        target: if f.window.is_empty() {
            format!("{}/{}", r.server, r.session)
        } else {
            format!("{}/{}:{}", r.server, r.session, f.window)
        },
        pane: f.pane.clone(),
        direct: pl.direct,
        pid: f.pid.clone(),
        session_id: ck.sid.clone(),
        cwd: ck.cwd.clone(),
        from: ck.from.clone(),
        status: ck.status.clone(),
        why: if r.a.reason.is_empty() {
            r.verb.clone()
        } else {
            r.a.reason.clone()
        },
        for_item: r.a.for_item.clone(),
        pr: r.a.pr.clone(),
        parked: agent_core::now_secs(),
        resume: pl.base.clone(),
        item: pl.item.clone(),
        ci_cancelled: String::new(),
    }
}

/// Write the ledger beside the live one, type /exit and wait for the claude to go, then move the
/// ledger into place. A refusal leaves the pane as it was.
#[allow(
    clippy::disallowed_methods,
    reason = "commits the ledger parked::stage wrote, once the claude has exited"
)]
fn exit_claude(env: &Env, r: &Run, f: &Found, ck: &Checked, pl: &Plan) -> Result<(), i32> {
    if !sys::leave_mode(&env.libs(), &r.server, &f.pane) {
        return Err(r.refuse(&format!(
            "pane {} is in a tmux mode that did not close, or its mode cannot be read; typed nothing",
            f.pane
        )));
    }
    let led = ledger_of(r, f, ck, pl);
    let tmp = parked::stage(&env.parked, &r.key, &led)
        .map_err(|_| r.refuse(&format!("cannot write to {}", env.parked.display())))?;
    let (srv, pane) = (r.server.as_str(), f.pane.as_str());
    // A fleet-dispatch pane closes with its claude, and with it the session, its @dispatch label
    // and the name its ledger is filed under; held open, it is respawned in place.
    if pl.direct {
        sys::tmux_do(
            srv,
            &["set-option", "-p", "-t", pane, "remain-on-exit", "on"],
        );
    }
    sys::tmux_do(srv, &["send-keys", "-t", pane, "Escape"]);
    sys::tmux_do(srv, &["send-keys", "-t", pane, "-l", "/exit"]);
    sys::tmux_do(srv, &["send-keys", "-t", pane, "Enter"]);
    let mut answered = String::new();
    let what = format!("claude {} to exit", f.pid);
    if !sys::poll_until(env, &what, || {
        sys::exited(env, srv, pane, &f.pid, r.a.stop, &mut answered)
    }) {
        let _ = fs::remove_file(&tmp);
        sys::tmux_do(srv, &["send-keys", "-t", pane, "Escape"]); // closes a dialog left open
        if pl.direct {
            sys::tmux_do(
                srv,
                &["set-option", "-p", "-u", "-t", pane, "remain-on-exit"],
            );
        }
        return Err(r.refuse(&format!("claude {} did not exit; look at the pane", f.pid)));
    }
    // A failed rename is not a refusal: the caller goes on, as it always has.
    let _ = fs::rename(&tmp, env.parked.join(&r.key));
    Ok(())
}

fn parked_msg(c: &Ctx, r: &Run, ck: &Checked) -> String {
    let mut m = format!("parked on {} ({})", c.name_of(&ck.from), ck.status);
    if !r.a.reason.is_empty() {
        m.push_str(&format!(", {}", r.a.reason));
    }
    if !r.a.for_item.is_empty() {
        m.push_str(&format!(" for {}", r.a.for_item));
    }
    if !r.a.pr.is_empty() {
        m.push_str(&format!(" {}", r.a.pr));
    }
    m
}

/// `park` or `move`, given the command line after the verb: its exit code.
pub fn park_flow(c: &Ctx, verb: &str, args: &[String]) -> i32 {
    let env = Env::new(c);
    let a = match parse_args(verb, args) {
        Ok(a) => a,
        Err(line) => {
            eprintln!("{line}");
            return 2;
        }
    };
    match run(c, &env, verb, a) {
        Ok(code) | Err(code) => code,
    }
}

fn run(c: &Ctx, env: &Env, verb: &str, a: Args) -> Result<i32, i32> {
    let mut r = resolve(c, env, verb, a)?;
    find_server(env, &mut r)?;
    let mut lock = Lock::default();
    // Every check from here reads the pane and the ledger as they are under the lock.
    if !r.a.dry {
        lock.take(env, &r.session).map_err(|m| r.refuse(&m))?;
    }
    let f = locate(env, &mut r)?;
    let ck = check(c, env, &r, &f)?;
    let pl = announce(c, env, &r, &f, &ck);
    if r.a.dry {
        return Ok(0);
    }
    exit_claude(env, &r, &f, &ck, &pl)?;
    let file: PathBuf = env.parked.join(&r.key);
    if verb == "move" {
        return Ok(unpark::unpark_ledger(
            c,
            env,
            "move",
            &file,
            &mut lock,
            Some(&ck.dest),
            "",
        ));
    }
    lock.release();
    println!(
        "claude-acct: parked {}: {}; claude-acct unpark {} resumes it",
        r.key,
        file.display(),
        r.key
    );
    sys::record(&r.key, &parked_msg(c, &r, &ck), Some("parked"), &ck.sid);
    if r.a.cancel_ci {
        // It names any run left and the retry.
        ci::cancel_ci(&Real(env), &env.wt_root.to_string_lossy(), &file);
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::{write, Scratch};
    use std::time::Duration;

    /// A server whose session `w` has pane %1 (shell 100), with a live claude under it per `(pid, session id)`.
    fn env(s: &Scratch, claudes: &[(&str, &str)]) -> Env {
        for (pid, sid) in claudes {
            write(
                &s.0.join(format!("proc/{pid}/stat")),
                &format!("{pid} (claude) S 100 1 1 0 -1\n"),
            );
            write(
                &s.0.join(format!("sessions/{pid}.json")),
                &format!(r#"{{"pid":"{pid}","sessionId":"{sid}","status":"idle","cwd":"/"}}"#),
            );
        }
        Env {
            proc: s.0.join("proc"),
            registry: s.0.join("sessions"),
            parked: s.0.join("parked"),
            home: s.0.clone(),
            local: s.0.clone(),
            poll: Duration::from_millis(1),
            timeout: 1,
            wt_root: s.0.clone(),
        }
    }

    fn run(pane: &str) -> Run {
        Run {
            verb: "park".into(),
            a: Args::default(),
            server: "srv".into(),
            session: "w".into(),
            window: String::new(),
            pane_t: pane.into(),
            to_dir: String::new(),
            what: "w".into(),
            key: String::new(),
        }
    }

    #[test]
    fn the_one_claude_of_a_session_is_found_and_two_are_refused() {
        let script = Script::new();
        script.ok("list-panes", "%1 100 0 main\n");
        let s = Scratch::new("locate-one");
        let mut r = run("");
        let found = locate(&env(&s, &[("200", "s1")]), &mut r).map(|f| f.pid);
        assert_eq!(found, Ok("200".into()));
        assert_eq!(r.key, "w");

        let s = Scratch::new("locate-two");
        let two = env(&s, &[("200", "s1"), ("201", "s2")]);
        assert_eq!(locate(&two, &mut run("")).map(|f| f.pid), Err(1));
    }

    #[test]
    fn a_ledger_of_another_session_on_the_same_pane_is_never_overwritten() {
        let script = Script::new();
        script.ok("list-panes", "%1 100 0 main\n");
        let s = Scratch::new("locate-held");
        let env = env(&s, &[("200", "s1")]);
        let pid = |r: &mut Run| locate(&env, r).map(|f| f.pid);
        write(&env.parked.join("w:%1"), "session_id=s1\n");
        let mut r = run("%1");
        assert_eq!(pid(&mut r), Ok("200".into()));
        assert_eq!(r.key, "w:%1");
        write(&env.parked.join("w:%1"), "session_id=other\n");
        assert_eq!(pid(&mut run("%1")), Err(1));
    }
}
