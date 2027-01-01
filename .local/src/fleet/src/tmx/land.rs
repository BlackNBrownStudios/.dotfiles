//! Moving a terminal between worlds. tmux has no cross-server switch-client, so a hop is
//! `detach-client -E "tmx land <world> <mode>"`: the client detaches and the same terminal attaches
//! to the other server, which reads as one motion. `land` is that far side, and it never reads
//! $TMUX, which -E leaves pointing at the server just left. A `<host>@<server>` target is a fleet
//! worker's world, attached over ssh in this terminal.
//!
//! Two ways in, on purpose: `hop` resumes where you were (the key you hit all day), `root` and
//! `page` go to the world's landing.

use super::{die, ensure, places, tm, worlds};
use crate::host_ssh;
use fleet_base::var;
use std::process::{Command, Stdio};

/// What a world key on a hopped worker client exits with (EX_TEMPFAIL): the request it recorded
/// waits under the client's token for `hop-take`.
pub const HOP_RC: i32 = fleet_base::EX_TEMPFAIL; // mechanism: the exit code land waits on

/// How the last step of a land reaches the server.
#[derive(Default, Clone)]
pub struct Arrive {
    /// The client is already on that server: switch it rather than replace it with an attach.
    pub switch: bool,
    /// The client to switch, empty for tmux's current one.
    pub client: String,
    /// tmux commands the attach runs once the client is on (a worker's hop request).
    pub chain: Vec<String>,
    /// `<server>/<session>:<window>`, the local place a hop to a worker came from, empty for none:
    /// where its end goes back to. The hop's far side reads it (`TMX_BACK`, [`Arrive::hopped`]), so
    /// no other land of the process is a hop back.
    pub back: String,
}

impl Arrive {
    /// The far side of a hop: `tmx land`, as [`enter`] has the client run it.
    pub fn hopped() -> Self {
        Self {
            back: var("TMX_BACK"),
            ..Default::default()
        }
    }
}

/// Where this client is now: (server, session, window, client tty). None outside tmux.
pub fn current_loc() -> Option<(String, String, String, String)> {
    if var("TMUX").is_empty() {
        return None;
    }
    // One display-message, not four: the fields have to describe the same moment.
    let loc = tm::here(&[
        "display-message",
        "-p",
        "#{socket_path}\t#{session_name}\t#{window_index}\t#{client_tty}",
    ])?;
    let f: Vec<&str> = loc.trim_end_matches('\n').split('\t').collect();
    let get = |i: usize| f.get(i).copied().unwrap_or("").to_string();
    let (sock, sess) = (get(0), get(1));
    if sock.is_empty() || sess.is_empty() {
        return None;
    }
    let srv = agent_core::names::basename(&sock).to_string();
    Some((srv, sess, get(2), get(3)))
}

/// The server this client is on, empty outside tmux.
pub fn current_server() -> String {
    current_loc().map(|l| l.0).unwrap_or_default()
}

/// Tell the user `why`: a message from a key, an error on a terminal. 0 either way from a key, since
/// run-shell shows a non-zero exit as a broken binding.
pub fn refuse(why: &str) -> i32 {
    if var("TMUX").is_empty() {
        return die(why);
    }
    tm::say(&format!("tmx: {why}"));
    0
}

/// The worlds always offered, running or not: hub and lab first so the picker order is stable,
/// then every manifest in glob order. Hidden ones are left out.
pub fn known_servers() -> Vec<String> {
    let mut out: Vec<String> = ["hub", "lab"]
        .iter()
        .filter(|n| !worlds::hidden(n))
        .map(|n| n.to_string())
        .collect();
    for (n, _) in worlds::files() {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// Every world to offer: the declared ones, then any other live server.
pub fn all_servers() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in known_servers().into_iter().chain(tm::live()) {
        if !s.is_empty() && !worlds::hidden(&s) && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

fn session_count(srv: &str) -> usize {
    tm::out(srv, &["list-sessions"]).lines().count()
}

/// ls: every world with its session count.
pub fn ls() -> i32 {
    for s in all_servers() {
        match session_count(&s) {
            0 => println!("{s:<10} (not running)"),
            n => println!("{s:<10} {n} session(s)"),
        }
    }
    0
}

pub fn is_world(name: &str) -> bool {
    worlds::hidden(name)
        || known_servers().iter().any(|s| s == name)
        || tm::live().iter().any(|s| s == name)
}

/// The last step of a land: switch the client there, or attach this terminal.
fn arrive(srv: &str, sess: &str, a: &Arrive) -> i32 {
    let t = format!("={sess}");
    let mut c = Command::new("tmux");
    c.args(["-L", srv]);
    if a.switch {
        c.arg("switch-client");
        if !a.client.is_empty() {
            c.args(["-c", &a.client]);
        }
        if !sess.is_empty() {
            c.args(["-t", &t]);
        }
        return tm::tty(&mut c);
    }
    c.arg("attach");
    if !sess.is_empty() {
        c.args(["-t", &t]);
    }
    // $TMUX is still set after a detach -E; attach refuses to nest while it is.
    c.args(&a.chain).env_remove("TMUX");
    tm::exec(&mut c)
}

/// The session attached most recently on `srv`, other than its landing.
fn recent_session(srv: &str) -> String {
    let landing = ensure::landing(srv);
    let mut v: Vec<(u64, String, String)> = tm::out(
        srv,
        &[
            "list-sessions",
            "-F",
            "#{session_last_attached} #{session_name}",
        ],
    )
    .lines()
    // As `sort -rn | cut -d' ' -f2-`: a line with no time is a name at 0, and a tie goes to the
    // later line in byte order.
    .map(|l| match l.split_once(' ') {
        Some((t, n)) => (t.parse().unwrap_or(0), l.to_string(), n.to_string()),
        None => (0, l.to_string(), l.to_string()),
    })
    .filter(|(_, _, n)| *n != landing)
    .collect();
    v.sort();
    v.pop().map(|(_, _, n)| n).unwrap_or_default()
}

/// land <server> [last|root|page|<session>[:<window>]]: the far side of a hop.
pub fn land(target: &str, mode: &str, a: &Arrive) -> i32 {
    if target.is_empty() {
        return die("land needs a server name");
    }
    let mode = if mode.is_empty() { "last" } else { mode };
    if let Some((host, srv)) = target.split_once('@') {
        return land_remote(target, host, srv, mode, a);
    }
    let named = !matches!(mode, "last" | "root" | "page");
    ensure::ensure(target, if named { mode } else { "" });
    if session_count(target) == 0 {
        tm::ok(
            target,
            &["new-session", "-A", "-d", "-s", target, "-c", &var("HOME")],
        );
        eprintln!("tmx: nothing {target} boots exists on this machine; opened a shell in ~");
    }
    if named {
        let (sess, win) = mode.split_once(':').unwrap_or((mode, ""));
        if tm::has(target, sess) {
            if !win.is_empty() {
                tm::ok(target, &["select-window", "-t", &format!("{sess}:{win}")]);
            }
            return arrive(target, sess, a);
        }
    }
    let landing = ensure::landing(target);
    if matches!(mode, "root" | "page") && !landing.is_empty() && tm::has(target, &landing) {
        let lwin = ensure::landing_window(target, &landing);
        if !lwin.is_empty() {
            tm::ok(
                target,
                &["select-window", "-t", &format!("{landing}:{lwin}")],
            );
        }
        ensure::refresh_landing(target, &landing, mode);
        return arrive(target, &landing, a);
    }
    let mut last = recent_session(target);
    if last.is_empty() {
        last = landing;
    }
    if !last.is_empty() && tm::has(target, &last) {
        return arrive(target, &last, a);
    }
    arrive(target, "", a)
}

fn ssh_env(tty: bool) -> host_ssh::Env {
    host_ssh::Env {
        tty,
        stdin: tty,
        deadline: 0,
        ..host_ssh::Env::from_env()
    }
}

fn command_of(argv: &[String]) -> Command {
    let mut c = Command::new(&argv[0]);
    c.args(&argv[1..]);
    c
}

/// A worker's server, attached over ssh. The token marks this client as a hop client: a world key
/// pressed over there records its request under it and detaches with [`HOP_RC`], and the request is
/// read back here and run, or, when the hop came from a local place (`a.back`), run there once back.
fn land_remote(target: &str, host: &str, srv: &str, mode: &str, a: &Arrive) -> i32 {
    let nanos = fleet_base::clock::since_epoch().subsec_nanos();
    let tok = format!("{}.{nanos}", std::process::id());
    let mut cmd: Vec<String> = [
        "env",
        &format!("TMX_HOP_TOKEN={tok}"),
        "tmux",
        "-L",
        srv,
        "attach",
    ]
    .map(String::from)
    .to_vec();
    // last, root and page: that server's most recent session, which is what attach picks.
    if !matches!(mode, "last" | "root" | "page") {
        cmd.extend(["-t".to_string(), format!("={mode}")]);
    }
    let mut rc = match host_ssh::argv(host, cmd, &ssh_env(true)) {
        Ok(v) => tm::tty(&mut command_of(&v)),
        Err(rc) => rc,
    };
    let req = if rc == HOP_RC {
        taken_request(host, &tok)
    } else {
        Vec::new()
    };
    if !req.is_empty() {
        rc = 0;
    }
    if a.back.is_empty() {
        if req.is_empty() {
            return rc;
        }
        return tm::exec(Command::new(tm::own()).args(&req));
    }
    if rc != 0 {
        eprintln!(
            "tmx: attach to {target} {mode} ended with rc {rc}; Enter goes back to {}",
            a.back
        );
        let mut s = String::new();
        let _ = std::io::stdin().read_line(&mut s);
    }
    let mut a = a.clone();
    let back = std::mem::take(&mut a.back);
    if !req.is_empty() {
        let mut words = vec![tm::own()];
        words.extend(req);
        a.chain = vec![
            ";".into(),
            "run-shell".into(),
            host_ssh::quoted(&words).trim_end().to_string(),
        ];
    }
    let (bsrv, bmode) = back.split_once('/').unwrap_or((&back, &back));
    land(bsrv, bmode, &a)
}

/// The request a world key on `host` recorded under `tok`, when it is one this machine runs.
fn taken_request(host: &str, tok: &str) -> Vec<String> {
    let take = ["tmx", "hop-take", tok].map(String::from).to_vec();
    let Ok(v) = host_ssh::argv(host, take, &ssh_env(false)) else {
        return Vec::new();
    };
    let req = tm::lines_of(command_of(&v).stdin(Stdio::null()));
    if !req.is_empty() && !request_ok(&req) {
        eprintln!(
            "tmx: {host} asked for a request this machine does not run: {}",
            req.join(" ")
        );
        return Vec::new();
    }
    req
}

/// Whether a request a worker sent back is one a world key sends: no popup command but tmx's picker
/// or a script this checkout ships (`@<path>`), no stray verb. The worker wrote it, so this machine
/// runs nothing else.
pub fn request_ok(req: &[String]) -> bool {
    match req.first().map(String::as_str).unwrap_or("") {
        "root" | "page" | "hop" | "toggle" | "back" | "board" | "open" => true,
        "popup" => match req {
            [_, t, p] if t == "tmx" => p == "pick",
            [_, c] => shipped(c).is_some(),
            _ => false,
        },
        w => req.len() == 1 && is_world(w),
    }
}

/// Go to `target` in `mode` from wherever this runs: a switch on the same server, a detach -E hop
/// from another, the newest terminal from a desktop key, else this terminal.
pub fn enter(target: &str, mode: &str) -> i32 {
    if worlds::hidden(target) {
        return refuse(&format!(
            "'{target}' is hidden on this machine ({}/hidden)",
            worlds::dir().display()
        ));
    }
    let own = tm::own();
    if !var("TMUX").is_empty() {
        let loc = current_loc();
        if loc.as_ref().is_some_and(|l| l.0 == target) {
            land(
                target,
                mode,
                &Arrive {
                    switch: true,
                    ..Default::default()
                },
            );
            return 0;
        }
        // A fleet worker's server is ssh in this terminal: carry the local place so a detach there
        // comes back. -E must run `land`, never hop: $TMUX still names the server being left.
        let back = match &loc {
            Some((s, sess, win, _)) if target.contains('@') && !sess.is_empty() => {
                format!(
                    "TMX_BACK={} ",
                    agent_core::conf::shell_quote(&format!("{s}/{sess}:{win}"))
                )
            }
            _ => String::new(),
        };
        tm::here(&[
            "detach-client",
            "-E",
            &format!("{back}{}", tm::line(&[&own, "land", target, mode])),
        ]);
        return 0;
    }
    // A desktop key, a waybar click: the hop belongs in the terminal typed in last.
    if !tm::stdin_tty() && drive_newest(target, mode) {
        return 0;
    }
    land(target, mode, &Arrive::default())
}

/// (server, client, pid) of the client typed in most recently, across every live world.
pub fn newest_client() -> Option<(String, String, String)> {
    let mut best: Option<(u64, String, String, String)> = None;
    for s in tm::live() {
        // The server is in the line, as each world's stub fixture and the bash it replaced wrote it.
        let fmt = format!("#{{client_activity}} {s} #{{client_name}} #{{client_pid}}");
        for l in tm::out(&s, &["list-clients", "-F", &fmt]).lines() {
            let f: Vec<&str> = l.split(' ').collect();
            let [t, _, name, pid] = f[..] else { continue };
            let t = t.parse().unwrap_or(0);
            if best.as_ref().is_none_or(|b| t > b.0) {
                best = Some((t, s.clone(), name.to_string(), pid.to_string()));
            }
        }
    }
    best.map(|(_, s, c, p)| (s, c, p))
}

/// A new kitty running `args`, when there is a display to put it on.
fn kitty(args: &[&str]) -> bool {
    if !tm::has_program("kitty") || (var("WAYLAND_DISPLAY").is_empty() && var("DISPLAY").is_empty())
    {
        return false;
    }
    let mut c = Command::new("setsid");
    c.args(["-f", "kitty"]).args(args).stdout(Stdio::null());
    tm::lines_of(&mut c);
    true
}

/// Hop the newest client to `target` and focus its terminal; with no client anywhere, a new one.
fn drive_newest(target: &str, mode: &str) -> bool {
    let own = tm::own();
    let Some((srv, client, pid)) = newest_client() else {
        return kitty(&["-e", &own, "land", target, mode]);
    };
    if srv == target {
        if land(
            target,
            mode,
            &Arrive {
                switch: true,
                client,
                ..Default::default()
            },
        ) != 0
        {
            return false;
        }
    } else if !tm::ok(
        &srv,
        &[
            "detach-client",
            "-t",
            &client,
            "-E",
            &tm::line(&[&own, "land", target, mode]),
        ],
    ) {
        return false;
    }
    focus_terminal(&pid);
    true
}

/// On Hyprland, focus the window whose process is an ancestor of `pid`. Nothing elsewhere.
fn focus_terminal(pid: &str) {
    if var("HYPRLAND_INSTANCE_SIGNATURE").is_empty() || !tm::has_program("hyprctl") {
        return;
    }
    let json = tm::lines_of(Command::new("hyprctl").args(["clients", "-j"])).join("\n");
    let wins: Vec<String> = fleet_base::json::parse(&json)
        .map(|v| v.items().iter().map(|c| c.at("pid").text()).collect())
        .unwrap_or_default();
    let mut pid = pid.to_string();
    while pid.parse::<u32>().is_ok_and(|p| p > 1) {
        if wins.contains(&pid) {
            let focus = format!("hl.dsp.focus({{ window = \"pid:{pid}\" }})");
            tm::lines_of(Command::new("hyprctl").args(["dispatch", &focus]));
            return;
        }
        pid = tm::lines_of(Command::new("ps").args(["-o", "ppid=", "-p", &pid]))
            .concat()
            .trim()
            .to_string();
    }
}

/// The tmux tool `@<path>` names under this checkout's .local.
fn shipped(word: &str) -> Option<String> {
    shipped_in(&fleet_base::checkout::local().ok()?, word)
}

/// The file `@<path>` names under `local`: one of its tmux tools (`src/tmux/...`), a relative path
/// with no `..`, a regular file and no symlink, so a worker's request runs nothing else here.
fn shipped_in(local: &std::path::Path, word: &str) -> Option<String> {
    let rel = word.strip_prefix('@')?;
    let path = std::path::Path::new(rel);
    let plain = path
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    let full = local.join(path);
    let file = std::fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_file());
    (plain && path.starts_with("src/tmux") && file).then(|| full.display().to_string())
}

/// popup <cmd> [arg...]: run it in a popup on the terminal typed in last and focus it, so a desktop
/// key shows a tool where you work. No terminal attached: one floating kitty. A `@<path>` command
/// is that file of this checkout.
pub fn popup(args: &[String]) -> i32 {
    if args.is_empty() {
        return die("popup needs a command");
    }
    let first = shipped(&args[0]);
    let mut words: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Some(f) = &first {
        words[0] = f;
    }
    let Some((srv, client, pid)) = newest_client() else {
        let mut k = vec!["--class", "floating-term", "-e"];
        k.extend(&words);
        if kitty(&k) {
            return 0;
        }
        return die("no tmux client is attached and no display to open a terminal on");
    };
    if !tm::ok(
        &srv,
        &[
            "display-popup",
            "-c",
            &client,
            "-E",
            "-w",
            "95%",
            "-h",
            "95%",
            &tm::line(&words),
        ],
    ) {
        return 1;
    }
    focus_terminal(&pid);
    0
}

/// client: "<server> <client>" of the terminal typed in last (scratch popup aims at it).
pub fn client() -> i32 {
    match newest_client() {
        Some((s, c, _)) => {
            println!("{s} {c}");
            0
        }
        None => die("no tmux client is attached to any world"),
    }
}

pub fn hop(target: &str) -> i32 {
    if target.is_empty() {
        return die("hop needs a server name");
    }
    if !is_world(target) {
        if var("TMUX").is_empty() {
            return die(&format!(
                "no world or command '{target}' (tmx ls lists the worlds)"
            ));
        }
        tm::say(&format!("tmx: no world or command '{target}'"));
        return 0;
    }
    enter(target, "last")
}

/// toggle: hub and lab, back and forth.
pub fn toggle() -> i32 {
    hop(if current_server() == "hub" {
        "lab"
    } else {
        "hub"
    })
}

/// root or page <world>: its landing.
pub fn landing(verb: &str, srv: &str) -> i32 {
    if srv.is_empty() {
        return die(&format!("{verb} needs a server name"));
    }
    enter(srv, verb)
}

/// goto <world> <session[:window]>, or goto <host>@<server>/<session>[:<window>] on a fleet worker.
pub fn goto(world: &str, sess: &str) -> i32 {
    if world.is_empty() {
        return die("goto needs a server name");
    }
    if world.contains('@') {
        let (world, sess) = match world.split_once('/') {
            Some((w, s)) if sess.is_empty() => (w, s),
            _ => (world, sess),
        };
        if !remote_ok(world, sess) {
            return 0;
        }
        return enter(world, sess);
    }
    if sess.is_empty() {
        return die("goto needs a session name");
    }
    enter(&ensure::declared_world(world, sess), sess)
}

/// board (Prefix+i): the hub board tab.
pub fn board() -> i32 {
    tm::lines_of(Command::new(format!("{}/.local/bin/hub", var("HOME"))).args(["tab", "home"]));
    goto("hub", "hub:board")
}

/// Whether `<host>@<server>` names a fleet worker, with a session to go to; says why not.
fn remote_ok(world: &str, sess: &str) -> bool {
    let (host, srv) = world.split_once('@').unwrap_or(("", ""));
    let why = if host.is_empty() || srv.is_empty() || sess.is_empty() {
        format!("goto {world} needs <host>@<server>/<session>[:<window>]")
    } else {
        let cfg = crate::hosts::Cfg::from_env();
        let rows = crate::hosts::rows(&cfg);
        if rows
            .as_ref()
            .is_ok_and(|r| r.iter().any(|h| h.at("name").text() == host))
        {
            return true;
        }
        let err = rows.err().map(|e| format!(": {e}")).unwrap_or_default();
        format!(
            "{host} is not a fleet worker ({} in home-config's inventory){err}",
            cfg.group
        )
    };
    refuse(&why);
    false
}

/// A picker row for a fleet host: a session on this world running `tmx ssh <host>`, marked with
/// @tmx_ssh so a same-named session that is something else is not taken for it.
pub fn open_ssh(host: &str) -> i32 {
    let srv = current_loc()
        .map(|l| l.0)
        .unwrap_or_else(|| crate::var_or("TMX_SSH_SERVER", "hub"));
    let mark = tm::out(
        &srv,
        &["list-sessions", "-F", "#{session_name}\t#{@tmx_ssh}"],
    )
    .lines()
    .find_map(|l| {
        l.split_once('\t')
            .filter(|(n, _)| *n == host)
            .map(|(_, m)| m == host)
    });
    match mark {
        None => {
            let q = agent_core::conf::shell_quote(host);
            let run = format!("{} ssh {q} || {{ printf '\\nssh to %s ended (%s); Enter closes\\n' {q} $?; read -r _; }}", agent_core::conf::shell_quote(&tm::own()));
            let home = var("HOME");
            let sid = tm::out(
                &srv,
                &[
                    "new-session",
                    "-d",
                    "-P",
                    "-F",
                    "#{session_id}",
                    "-s",
                    host,
                    "-c",
                    &home,
                    &run,
                ],
            );
            if !sid.trim().is_empty() {
                tm::ok(&srv, &["set-option", "-t", sid.trim(), "@tmx_ssh", host]);
            }
        }
        Some(false) => {
            return refuse(&format!(
                "a session named {host} on {srv} is not its fleet ssh"
            ))
        }
        Some(true) => {}
    }
    enter(&srv, host)
}

/// ssh <host>: an interactive login shell on a fleet host.
pub fn ssh(host: &str) -> i32 {
    if host.is_empty() {
        return die("ssh needs a host name");
    }
    let cmd = ["sh", "-c", "exec \"${SHELL:-sh}\" -l"]
        .map(String::from)
        .to_vec();
    match host_ssh::argv(host, cmd, &ssh_env(true)) {
        Ok(v) => tm::tty(&mut command_of(&v)),
        Err(rc) => rc,
    }
}

/// reload: source the tmux conf on every live server.
pub fn reload() -> i32 {
    let conf = crate::env_set("TMUX_CONF").unwrap_or_else(|| format!("{}/.tmux.conf", var("HOME")));
    for s in tm::live() {
        tm::ok(&s, &["source-file", &conf]);
    }
    if !var("TMUX").is_empty() {
        tm::say(&format!("tmx: reloaded {conf} on every server"));
    }
    0
}

/// back (Prefix+L): the place before this one. A window closed since means its session.
pub fn back() -> i32 {
    let tty = current_loc().map(|l| l.3).unwrap_or_default();
    let place = if tty.is_empty() {
        None
    } else {
        places::before(&tty)
    };
    let Some((srv, sess, win)) =
        place.filter(|(s, n, _)| !s.is_empty() && !n.is_empty() && tm::has(s, n))
    else {
        tm::say("tmx: no last place");
        return 0;
    };
    let live = tm::out(
        &srv,
        &[
            "list-windows",
            "-t",
            &format!("={sess}"),
            "-F",
            "#{window_id}",
        ],
    );
    let to = if live.lines().any(|w| w == win) {
        format!("{sess}:{win}")
    } else {
        sess
    };
    enter(&srv, &to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn a_worker_request_runs_only_world_keys() {
        let s = Script::new();
        s.env("TMUX_SERVERS_DIR", "/nonexistent")
            .ok("has-session", "");
        let r = |w: &[&str]| request_ok(&w.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(r(&["root", "hub"]));
        assert!(r(&["popup", "tmx", "pick"]));
        assert!(!r(&["popup", "tmx", "rm"]));
        assert!(!r(&["popup", "sh", "pick"]));
        assert!(!r(&["popup", "@../../etc/passwd"]));
        let d = fleet_base::test_util::Scratch::new("shp");
        std::fs::create_dir_all(d.0.join("src/tmux")).unwrap();
        std::fs::create_dir_all(d.0.join("bin")).unwrap();
        std::fs::write(d.0.join("src/tmux/a.sh"), "").unwrap();
        std::fs::write(d.0.join("bin/x"), "").unwrap();
        std::os::unix::fs::symlink(d.0.join("bin/x"), d.0.join("src/tmux/l")).unwrap();
        let full = d.0.join("src/tmux/a.sh").display().to_string();
        assert_eq!(shipped_in(&d.0, "@src/tmux/a.sh"), Some(full));
        for bad in [
            "@src/tmux/../tmux/a.sh",
            "@/etc/passwd",
            "@",
            "src/tmux/a.sh",
            "@src/tmux/b.sh",
            "@bin/x",
            "@src/tmux/l",
            "@src/tmux",
        ] {
            assert_eq!(shipped_in(&d.0, bad), None, "{bad}");
        }
        assert!(r(&["hub"]));
        assert!(!r(&["hub", "x"]));
    }

    #[test]
    fn enter_on_the_same_server_switches_the_client() {
        let s = Script::new();
        s.env("TMUX", "/tmp/tmux-1/hub,1,0")
            .env("TMUX_SERVERS_DIR", "/nonexistent")
            .ok(
                "display-message -p #{socket_path}",
                "/tmp/tmux-1/hub\tnotes\t1\t/dev/pts/3\n",
            )
            .ok("tmux -L hub list-sessions", "notes\n")
            .ok("has-session -t =notes", "")
            .env("HOME", "/h")
            .ok("new-session -A -d -s hub", "")
            .ok("switch-client", "");
        assert_eq!(enter("hub", "notes"), 0);
        assert!(
            s.log()
                .iter()
                .any(|l| l.contains("tmux -L hub switch-client -t =notes")),
            "{:?}",
            s.log()
        );
    }

    #[test]
    fn enter_from_another_server_hops_with_detach() {
        let s = Script::new();
        s.env("TMUX", "/tmp/tmux-1/lab,1,0")
            .env("TMUX_SERVERS_DIR", "/nonexistent")
            .ok(
                "display-message -p #{socket_path}",
                "/tmp/tmux-1/lab\tx\t1\t/dev/pts/3\n",
            )
            .ok("detach-client -E", "");
        assert_eq!(enter("hub", "a b"), 0);
        let log = s.log().join("\n");
        assert!(log.contains(r"land hub a\ b"), "{log}");
        assert!(!log.contains("TMX_BACK"), "{log}");
    }

    #[test]
    fn a_hop_to_a_worker_carries_the_place_back() {
        let s = Script::new();
        s.env("TMUX", "/tmp/tmux-1/hub,1,0")
            .env("TMUX_SERVERS_DIR", "/nonexistent")
            .ok(
                "display-message -p #{socket_path}",
                "/tmp/tmux-1/hub\tnotes\t2\t/dev/pts/3\n",
            )
            .ok("detach-client -E", "");
        assert_eq!(enter("razer@lab", "w"), 0);
        assert!(
            s.log().join("\n").contains("TMX_BACK=hub/notes:2 "),
            "{:?}",
            s.log()
        );
    }

    #[test]
    fn a_hop_goes_back_to_its_place_and_a_later_land_does_not() {
        let s = Script::new();
        let worker = format!("{}@lab", crate::hosts::this_host());
        s.env("TMUX_SERVERS_DIR", "/nonexistent")
            .env("TMX_BACK", "hub/notes:2")
            .ok("attach -t =w", "")
            .ok("tmux -L hub list-sessions", "notes\n")
            .ok("has-session -t =notes", "")
            .ok("select-window -t notes:2", "")
            .ok("tmux -L hub attach -t =notes", "");
        assert_eq!(land(&worker, "w", &Arrive::hopped()), 0);
        assert_eq!(s.count("tmux -L hub attach -t =notes"), 1, "{:?}", s.log());
        // The variable is still set: only the verb's own arrival reads it.
        assert_eq!(land(&worker, "w", &Arrive::default()), 0);
        assert_eq!(s.count("tmux -L hub attach -t =notes"), 1, "{:?}", s.log());
    }

    #[test]
    fn newest_client_is_the_latest_activity_on_any_server() {
        let s = Script::new();
        s.env("TEST_LIVE", "hub lab")
            .ok("tmux -L hub list-clients", "100 hub /dev/pts/1 11\n")
            .ok(
                "tmux -L lab list-clients",
                "300 lab /dev/pts/2 22\n200 lab /dev/pts/3 33\n",
            );
        assert_eq!(
            newest_client(),
            Some(("lab".into(), "/dev/pts/2".into(), "22".into()))
        );
    }

    #[test]
    fn a_bad_goto_target_says_what_it_needs() {
        let s = Script::new();
        s.env("TMUX", "x").ok("display-message", "");
        assert_eq!(goto("razer@", ""), 0);
        assert!(s
            .log()
            .join("\n")
            .contains("needs <host>@<server>/<session>"));
    }
}
