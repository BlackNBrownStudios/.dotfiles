//! Starting a pass in its tmux pane: the launcher the pane runs (the runner's environment, the
//! account, the lean flags and the prompt), the pass session made from its world,
//! the pane taken or opened, and the one pass left on the pass server.

use super::{ledger, routes, sys, Ctx};
use crate::core_cli::telemetry;
use crate::{acct, env_set, which};
use agent_core::conf::shell_quote;
use agent_core::session::home;
use fleet_base::json::Value;
use std::collections::HashSet;
use std::path::Path;
use std::process::{Command, Stdio};

/// The runner's environment a pass pane carries, since a tmux pane gets the server's, not the
/// caller's. That includes the conf's caps: agentctl-run checks them again in the pane, and
/// without them it holds the pass to budget.rs's defaults, not the caps the run read.
const CARRIED: [&str; 14] = [
    "PATH",
    "AGENTCTL_NAME",
    "AGENTCTL_INBOX",
    "AGENTCTL_STATE_DIR",
    "CLAUDE_TELEMETRY_SERVICE",
    "HARNESS",
    "ROUTE",
    "DATA_CLASS",
    "FLEET_SHEPHERD_DIR",
    "FLEET_STATE_FILE",
    "FLEET_SHEPHERD_LEASE_MIN",
    "BUDGET_CALL_USD",
    "BUDGET_DAY_USD",
    "MAX_CALLS_HOUR",
];

pub(super) fn tmux(ctx: &Ctx, args: &[&str]) -> Command {
    let mut c = sys::cmd(&["tmux", "-L", &ctx.server]);
    c.args(args);
    c
}

/// The skill a pass runs: the one this runner's conf names, so a rename is one edit there.
pub fn pass_skill(ctx: &Ctx) -> Option<String> {
    let o = sys::run(sys::cmd(&["agentctl", "skill", &ctx.name]));
    if o.rc == 0 && !o.out.is_empty() {
        return Some(o.out);
    }
    let n = &ctx.name;
    eprintln!("fleet-shepherd: no SKILL= in the {n} conf (agentctl skill {n})");
    None
}

/// The pass's prompt: its skill's pass verb, the roles its lines route to, the lines, and the
/// handover from the pass it replaces.
fn prompt(ctx: &Ctx, skill: &str, due: &str, hand: Option<&Path>) -> String {
    let mut p = format!("/{skill} pass\n\n{}", routes::pass_roles(ctx, due));
    let lines = if due.is_empty() { "nothing" } else { due };
    p += &format!("\nDue this pass (from fleet-shepherd due):\n{lines}\n");
    if let Some(h) = hand {
        p += &format!("\nHandover: {}\n", h.display());
    }
    p.trim_end_matches('\n').to_string()
}

/// The account a pass starts on, empty for the main one: the one `claude-acct room` names. With
/// none it is the best there is (`claude-acct pick`), so the pass still runs, and the human hears
/// once, at normal: room's own last line names that account and how far past its pace it is.
fn pass_account(ctx: &Ctx) -> String {
    let noroom = ctx.ledger.join(".noroom");
    let room = acct::TOOL.call(&["room"]).run();
    if room.rc == 0 {
        let _ = std::fs::remove_file(&noroom);
        return room.out.trim_end_matches('\n').to_string();
    }
    if !noroom.exists() {
        // lossy: a mark not written only says the no-room notice once more
        let _ = std::fs::write(&noroom, "");
        let last = room.err.trim_end_matches('\n').lines().last().unwrap_or("");
        let why = last.strip_prefix("claude-acct: ").unwrap_or(last);
        let mut body =
            "Passes keep running on the closest account and dispatch starts nothing new."
                .to_string();
        let mut ch = why.chars();
        if let Some(first) = ch.next() {
            body += &format!(" {}{}.", first.to_uppercase(), ch.as_str());
        }
        let title = "No account has room for new starts";
        sys::page(&["-p", "normal", "-t", title, &body]);
    }
    sys::tool(acct::TOOL.call(&["pick"])).out
}

/// Every `.md` under `dir`, following links as `find -L` does, as `a/b` for `a/b.md`.
fn md_files(dir: &Path, rel: &str, depth: usize, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = dir.join(&name);
        let is_dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
        let at = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if is_dir && depth < 16 {
            md_files(&path, &at, depth + 1, out);
        } else if let Some(stem) = at.strip_suffix(".md").filter(|_| !is_dir) {
            out.push(stem.to_string());
        }
    }
}

/// Every deployed skill, in glob order, then every command as `dir:name`.
fn deployed() -> Vec<String> {
    let skills = home().join(".claude/skills");
    let mut names: Vec<String> = std::fs::read_dir(&skills)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.retain(|n| !n.starts_with('.') && skills.join(n).join("SKILL.md").exists());
    names.sort_by(|a, b| fleet_base::ere::collate(a, b));
    let mut cmds = Vec::new();
    md_files(&home().join(".claude/commands"), "", 0, &mut cmds);
    cmds.sort_by(|a, b| fleet_base::ere::collate(a, b));
    names.extend(cmds.into_iter().map(|c| c.replace('/', ":")));
    names
}

/// The `deployed` names the routing `table` has no row for, each once.
fn name_only(table: &str, deployed: Vec<String>) -> Vec<String> {
    let keep: HashSet<&str> = table
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').nth(1))
        .collect();
    let mut seen = HashSet::new();
    deployed
        .into_iter()
        .filter(|n| !n.is_empty() && !keep.contains(n.as_str()) && seen.insert(n.clone()))
        .collect()
}

/// The claude flags that start a pass with only what its roles use: `--tools` from the conf's
/// PASS_TOOLS, and every deployed skill and command the routing table names no row for listed by
/// name only, so the human talking to a pass can still call one. Measured 2026-11-07: a pass
/// listed 112 skills in 21,404 chars and used four, all in the table.
fn lean_flags(ctx: &Ctx) -> String {
    let mut f = String::new();
    if let Some(t) = env_set("PASS_TOOLS") {
        if telemetry::tool_list(&t) {
            f += &format!(" --tools {}", shell_quote(&t));
        } else {
            let n = &ctx.name;
            eprintln!(
                "{n}: PASS_TOOLS is not a comma list of tool names: {t}; the pass gets every tool"
            );
        }
    }
    let table = sys::slurp(&ctx.functions);
    let off: Vec<(String, Value)> = name_only(&table, deployed())
        .into_iter()
        .map(|n| (n, Value::Str("name-only".into())))
        .collect();
    if !off.is_empty() {
        let s = Value::Obj(vec![("skillOverrides".into(), Value::Obj(off))]).to_json();
        f += &format!(" --settings {}", shell_quote(&s));
    }
    f
}

/// The script the pass pane runs: the runner's environment, its live ssh agent (a worker takes
/// only an agent key over BatchMode ssh, and a hub pane holds whatever the last client to attach
/// brought, ar-5878), the conf's MODEL, the account, the launch environment's exports, then `tail`,
/// the agentctl-run command line.
fn launcher(ctx: &Ctx, id: &str, model: &str, acct: &str, tail: &str) -> String {
    let z = fleet_base::clock::utc_z(sys::now());
    let mut s = format!(
        "#!/usr/bin/env bash\n# fleet-shepherd pass {id}, {} {} UTC. The tmux pane runs this.\n",
        &z[..10],
        &z[11..16]
    );
    let lease = ctx.lease_min.to_string();
    for v in CARRIED {
        let val = if v == "FLEET_SHEPHERD_LEASE_MIN" {
            Some(lease.clone())
        } else {
            env_set(v)
        };
        if let Some(val) = val {
            s += &format!("export {v}={}\n", shell_quote(&val));
        }
    }
    // A dead socket (a hand run from a forwarded ssh shell since closed) would replace the pane's own.
    if let Some(sock) = env_set("SSH_AUTH_SOCK") {
        use std::os::unix::fs::FileTypeExt;
        if std::fs::metadata(&sock).is_ok_and(|m| m.file_type().is_socket()) {
            s += &format!("export SSH_AUTH_SOCK={}\n", shell_quote(&sock));
        }
    }
    s += "export FLEET_SHEPHERD_HOLDER=runner\n";
    if !model.is_empty() {
        s += &format!("export MODEL={}\n", shell_quote(model));
    }
    // agentctl-run spends from AGENTCTL_ACCOUNT ("default" is main) and ignores CLAUDE_CONFIG_DIR.
    let acct = if acct.is_empty() { "default" } else { acct };
    s += &format!("export AGENTCTL_ACCOUNT={}\n", shell_quote(acct));
    let home = home();
    // Computed here, from the runner's own environment.
    s += &telemetry::sourced(&home).exports();
    s + "exec " + tail
}

/// The pass session, made from its world's manifest as tmx makes every world. With no server, one
/// started from the runner's unit would die with the unit, so it gets a scope, and the user
/// manager's environment, as one started at login does: a server hands its starter's environment
/// to every session it makes, and started from the runner's every hub session read as the
/// shepherd (2026-11-20). A value systemd prints escaped (`$'...'`) is left out. False only when
/// there is no user manager to read.
fn ensure_session(ctx: &Ctx) -> bool {
    if agent_core::tmux::has_session(&ctx.server, &ctx.session, fleet_base::status) {
        return true;
    }
    let ensure = ["ensure", ctx.server.as_str(), ctx.session.as_str()];
    if sys::quiet(tmux(ctx, &["list-sessions"])) == 0 || which("systemd-run").is_none() {
        let mut argv = vec!["tmx"];
        argv.extend(ensure);
        sys::quiet(sys::cmd(&argv));
        return true;
    }
    let shown = sys::run(sys::cmd(&["systemctl", "--user", "show-environment"])).out;
    let Some(uenv) = user_env(&shown) else {
        let (n, s) = (&ctx.name, &ctx.server);
        eprintln!("{n}: no user manager environment (systemctl --user show-environment); the {s} server is not started");
        return false;
    };
    let tmx = which("tmx")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut argv = vec![
        "systemd-run",
        "--user",
        "--scope",
        "--expand-environment=no",
        "--quiet",
        "env",
        "-i",
    ];
    argv.extend(uenv);
    argv.push(&tmx);
    argv.extend(ensure);
    sys::quiet(sys::cmd(&argv));
    true
}

/// The `NAME=value` lines of `systemctl --user show-environment` a server can start with, an escaped
/// one left out; None when they hold no PATH, which no user manager's environment is without.
fn user_env(shown: &str) -> Option<Vec<&str>> {
    let escaped = |l: &str| {
        l.split_once('=').is_some_and(|(k, v)| {
            k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && v.starts_with("$'")
        })
    };
    let env: Vec<&str> = shown.lines().filter(|l| !escaped(l)).collect();
    env.iter().any(|l| l.starts_with("PATH=")).then_some(env)
}

/// One pane on the pass server: see [`pass_panes`].
type PassPane = (String, String, String, bool);

/// `(pane, session, window name, is a pass)` for every pane on the pass server a pass was launched
/// in: launch marks each with @shepherd_pass, which respawn-pane keeps, so a pane id reused after a
/// server restart, or a window that only carries the name, does not have it. A marked pane is still
/// a pass while its start command is the launcher; only the launcher's name is matched, because
/// tmux re-quotes the command and a ledger path with a space never matched whole.
fn pass_panes(ctx: &Ctx) -> Vec<PassPane> {
    let fmt =
        "#{pane_id}\t#{session_name}\t#{window_name}\t#{@shepherd_pass}\t#{pane_start_command}";
    marked_panes(&sys::run(tmux(ctx, &["list-panes", "-a", "-F", fmt])).out)
}

/// The marked panes of [`pass_panes`]' `list-panes` output.
fn marked_panes(out: &str) -> Vec<PassPane> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(5, '\t').collect();
            let marked = f.get(3).is_some_and(|m| !m.is_empty());
            let is = f.get(4).is_some_and(|c| c.contains("/.pass.sh"));
            marked.then(|| (f[0].to_string(), f[1].to_string(), f[2].to_string(), is))
        })
        .collect()
}

/// The pane the new pass runs in is the only shepherd on the pass server. Every other pass pane
/// closes; a marked pane now running something else loses the mark and keeps running. Another
/// window named for the pass in the pass session takes its command's name, so neither the panel
/// nor the human reads a second shepherd (two did on 2026-11-05).
fn one_pass(ctx: &Ctx, pane: &str) {
    for (p, _, _, is) in pass_panes(ctx) {
        if p.is_empty() || p == pane {
            continue;
        }
        let c = if is {
            tmux(ctx, &["kill-pane", "-t", &p])
        } else {
            tmux(ctx, &["set-option", "-p", "-u", "-t", &p, "@shepherd_pass"])
        };
        sys::quiet(c);
    }
    let keep = sys::run(tmux(
        ctx,
        &["display-message", "-p", "-t", pane, "#{window_id}"],
    ))
    .out;
    let at = format!("={}", ctx.session);
    let fmt = "#{window_id}\t#{window_name}";
    let windows = sys::run(tmux(ctx, &["list-windows", "-t", &at, "-F", fmt])).out;
    for wid in strays(&windows, &ctx.window, &keep) {
        let cur = "#{pane_current_command}";
        let mut name = sys::run(tmux(ctx, &["display-message", "-p", "-t", wid, cur])).out;
        if name.is_empty() || name == ctx.window {
            name = format!("{}-stray", ctx.window);
        }
        sys::quiet(tmux(ctx, &["rename-window", "-t", wid, &name]));
    }
}

/// The ids of the windows named `window` other than `keep`, from `<id>\t<name>` lines. None when `keep` is empty:
/// tmux could not say which one is the pass's, so any of them may be.
fn strays<'a>(windows: &'a str, window: &str, keep: &str) -> Vec<&'a str> {
    windows
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(wid, name)| !keep.is_empty() && *name == window && *wid != keep)
        .map(|(wid, _)| wid)
        .collect()
}

/// The first pane still running a pass in `window` of `session`, "" for none.
fn pane_in_window(panes: Vec<PassPane>, session: &str, window: &str) -> String {
    panes
        .into_iter()
        .find(|(_, s, w, is)| *is && s == session && w == window)
        .map(|r| r.0)
        .unwrap_or_default()
}

/// The pane the pass starts in: `pane` (the last pass's) or a pass pane already in the pass window,
/// respawned, else a new window in the pass session. Empty when tmux refused.
fn open_pane(ctx: &Ctx, pane: &str, cmd: &str) -> String {
    let cwd = ctx.pass_cwd.to_string_lossy();
    let pane = if pane.is_empty() {
        pane_in_window(pass_panes(ctx), &ctx.session, &ctx.window)
    } else {
        pane.to_string()
    };
    if !pane.is_empty() {
        let mut c = tmux(ctx, &["respawn-pane", "-k", "-t", &pane, "-c", &cwd, cmd]);
        let ok = fleet_base::succeeds(c.stdin(Stdio::null()));
        return if ok { pane } else { String::new() };
    }
    let at = format!("={}:", ctx.session);
    let fmt = "#{pane_id}";
    let mut c = tmux(
        ctx,
        &[
            "new-window",
            "-d",
            "-P",
            "-F",
            fmt,
            "-t",
            &at,
            "-n",
            &ctx.window,
            "-c",
            &cwd,
            cmd,
        ],
    );
    match fleet_base::output(c.stdin(Stdio::null()).stderr(Stdio::inherit())) {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .trim_end_matches('\n')
            .to_string(),
        _ => String::new(),
    }
}

/// Wait for claude's ready line in the pane once bypass is on (agent_core::launch_ready, claude-acct trust).
fn wait_ready(ctx: &Ctx, pane: &str) {
    let harnesses = env_set("DISPATCH_HARNESSES").unwrap_or_else(|| {
        home()
            .join(".config/agentctl/harnesses.json")
            .to_string_lossy()
            .into_owned()
    });
    let ready =
        match agent_core::launch_ready::launch_ready(&harnesses, "claude", "bypassPermissions") {
            Ok(text) => text,
            Err(why) => {
                eprintln!(
                    "{}: the pass pane is not waited on, claude's ready is unknown: {why}",
                    ctx.name
                );
                return;
            }
        };
    let trust = acct::TOOL.call(&["trust", &ctx.server, pane, &ready]);
    if !ready.is_empty() && trust.run().rc != 0 {
        eprintln!(
            "{}: claude did not show \"{ready}\"; look at the pane: {}",
            ctx.name,
            ctx.attach()
        );
    }
}

/// Write the pane's launcher and start it in `pane` (the last pass's, empty for none), then make it
/// the only pass, give it the lease and the pane tag, and wait for claude's ready. False when no
/// pane could be started.
pub fn launch_pass(
    ctx: &Ctx,
    skill: &str,
    id: &str,
    due: &str,
    hand: Option<&Path>,
    pane: &str,
) -> bool {
    let n = due.lines().filter(|l| !l.is_empty()).count();
    let acct = pass_account(ctx);
    let model = env_set("MODEL").unwrap_or_default();
    let tail = format!(
        "agentctl-run --role observe --session-id {}{} {}\n",
        shell_quote(id),
        lean_flags(ctx),
        shell_quote(&prompt(ctx, skill, due, hand))
    );
    let script = ctx.ledger.join(".pass.sh");
    if std::fs::write(&script, launcher(ctx, id, &model, &acct, &tail)).is_err() {
        return false;
    }
    let proof_mark = ctx.ledger.join(format!(".proof-{id}"));
    let log = super::ledger::live_log(&ctx.ledger);
    let _ = crate::proof::Watch::new(&[&log]).mark(&proof_mark);
    if !ensure_session(ctx) {
        return false;
    }
    let pane = open_pane(
        ctx,
        pane,
        &format!("bash {}", shell_quote(&script.to_string_lossy())),
    );
    if pane.is_empty() {
        let _ = std::fs::remove_file(&proof_mark);
        return false;
    }
    if sys::quiet(tmux(
        ctx,
        &["set-option", "-p", "-t", &pane, "@shepherd_pass", "1"],
    )) != 0
    {
        eprintln!("{}: could not mark pane {pane} as the pass, so a run that loses .pass cannot find it: {}", ctx.name, ctx.attach());
    }
    let pass = ctx.ledger.join(".pass");
    let line = format!("{id}\t{}\t{n}\t{pane}\n", sys::now());
    agent_core::files::report_write(&pass, std::fs::write(&pass, line));
    // The pass is the shepherd: no pass moves it, and fleet-sessions counts it apart from the agent
    // sessions. fleet-sessions label needs a live session, and this one is still starting, so the
    // labels are written as fleet-sessions keeps them.
    let labels = ctx.ledger.join("labels");
    if std::fs::create_dir_all(&labels).is_ok() {
        let f = labels.join(id);
        agent_core::files::report_write(&f, std::fs::write(&f, "manual\nshepherd\n"));
    }
    // The lease moves to the new pass now, before it runs: from here the last pass is refused.
    ledger::write_lease(ctx, "runner", id);
    one_pass(ctx, &pane);
    ledger::tag_pane(ctx, sys::now() + ctx.lease_min * 60, Some(&pane));
    wait_ready(ctx, &pane);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shepherd::cli::tests::ctx;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_tool_list_is_comma_separated_words() {
        assert!(telemetry::tool_list("Bash,Read,Skill"));
        assert!(telemetry::tool_list("mcp_x"));
        assert!(!telemetry::tool_list("Bash, Read"));
        assert!(!telemetry::tool_list("Bash,,Read"));
        assert!(!telemetry::tool_list(""));
    }

    #[test]
    fn a_skipped_escape_still_leaves_a_servers_environment_a_path() {
        let shown = "PATH=/bin\nA_1=$'x\\n'\nB=$HOME\nno-name=$'kept'\nnot a pair";
        assert_eq!(
            user_env(shown),
            Some(vec![
                "PATH=/bin",
                "B=$HOME",
                "no-name=$'kept'",
                "not a pair"
            ])
        );
        assert_eq!(user_env("A=1\nXPATH=/bin"), None);
        assert_eq!(user_env("PATH=$'/bin'"), None);
    }

    #[test]
    fn a_pass_pane_is_marked_and_still_runs_the_launcher() {
        let out = "%1\thub\tshepherd\t\tbash /l/.pass.sh\n\
                   %2\thub\tshepherd\t1\tvim notes\n\
                   %3\tlab\tshepherd\t1\tbash '/a b/.pass.sh'\n\
                   %4\thub\tother\t1\tbash /l/.pass.sh\n\
                   %5\thub\tshepherd\t1\tbash /l/.pass.sh\twith a tab";
        let panes = marked_panes(out);
        let read: Vec<(&str, bool)> = panes.iter().map(|p| (p.0.as_str(), p.3)).collect();
        assert_eq!(
            read,
            [("%2", false), ("%3", true), ("%4", true), ("%5", true)]
        );
        assert_eq!(pane_in_window(panes.clone(), "hub", "shepherd"), "%5");
        assert_eq!(pane_in_window(panes, "none", "shepherd"), "");
    }

    #[test]
    fn commands_are_the_md_files_at_any_depth_under_sixteen() {
        let d = Scratch::new("launch-md");
        std::fs::create_dir_all(d.0.join("a/b")).unwrap();
        std::fs::create_dir_all(d.0.join("dir.md")).unwrap();
        for f in ["top.md", "a/one.md", "a/b/two.md", "a/skip.txt"] {
            std::fs::write(d.0.join(f), "").unwrap();
        }
        let read = |depth: usize| {
            let mut out = Vec::new();
            md_files(&d.0, "", depth, &mut out);
            out.sort();
            out
        };
        assert_eq!(read(0), ["a/b/two", "a/one", "top"]);
        assert_eq!(read(15), ["a/one", "top"]);
        assert_eq!(read(16), ["top"]);
    }

    #[test]
    fn the_prompt_names_the_lines_and_the_handover() {
        let d = Scratch::new("launch-prompt");
        let c = ctx(&d.0);
        let p = prompt(
            &c,
            "fleet-lead",
            "nightly red: a\n",
            Some(Path::new("/l/.hand")),
        );
        assert!(p.starts_with("/fleet-lead pass\n\n"), "{p}");
        assert!(
            p.ends_with("\nDue this pass (from fleet-shepherd due):\nnightly red: a\n\n\nHandover: /l/.hand"),
            "{p}"
        );
        let p = prompt(&c, "fleet-lead", "", None);
        assert!(
            p.ends_with("\nDue this pass (from fleet-shepherd due):\nnothing"),
            "{p}"
        );
    }

    #[test]
    fn the_launcher_exports_the_account_the_model_and_the_lease() {
        let d = Scratch::new("launch-script");
        let c = ctx(&d.0);
        let s = launcher(&c, "sid", "", "", "agentctl-run x\n");
        assert!(
            s.starts_with("#!/usr/bin/env bash\n# fleet-shepherd pass sid, "),
            "{s}"
        );
        assert!(s.contains("\nexport FLEET_SHEPHERD_LEASE_MIN=30\n"), "{s}");
        assert!(s.contains("\nexport AGENTCTL_ACCOUNT=default\n"), "{s}");
        assert!(!s.contains("export MODEL="), "{s}");
        assert!(s.ends_with("exec agentctl-run x\n"), "{s}");
        let s = launcher(&c, "sid", "opus", "work", "x");
        assert!(s.contains("\nexport MODEL=opus\n"), "{s}");
        assert!(s.contains("\nexport AGENTCTL_ACCOUNT=work\n"), "{s}");
    }

    #[test]
    fn a_pass_lists_by_name_alone_each_deployed_name_the_table_has_no_row_for() {
        let deployed = ["shepherd", "dream", "", "dream", "fix"].map(String::from);
        assert_eq!(
            name_only("# x\tdream\nnudge\tshepherd\tv\n", deployed.to_vec()),
            ["dream", "fix"]
        );
    }

    #[test]
    fn a_stray_window_has_the_passs_name_and_is_not_the_one_kept() {
        let windows = "@1\tshepherd\n@2\tshepherd\n@3\tother\nbroken";
        assert_eq!(strays(windows, "shepherd", "@1"), ["@2"]);
        assert!(strays(windows, "shepherd", "").is_empty());
    }
}
