//! `agentctl`, the runners' tool: the front's verbs and help. Each verb's code is the module beside this
//! one that owns it (read verbs here and in `list`, `liveness`; the unit verbs in `control` and `reload`;
//! the status contract in `report`). kblab fronts these, and ar-10162 retires the name.

use crate::agentctl::{self as ac, conf, control, list, liveness, reload, report, unit, Env};
use std::path::Path;

const HELP: &str = include_str!("help.txt");

/// `agentctl ARGS`: the verb the first word names; help for none.
pub fn main(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let env = Env::from_env();
    // The status, args and ledgers live under it: every verb may write there (the bash made it first).
    let _ = std::fs::create_dir_all(&env.state_dir);
    match a.as_slice() {
        [] | ["help" | "--help" | "-h", ..] => {
            print!("{HELP}");
            0
        }
        ["list" | "status" | "skill" | "enabled" | "stage-free" | "liveness" | "catch-up", ..] => {
            read(&env, &a)
        }
        ["report", rest @ ..] => report::report(&env, &own(rest)),
        ["start", rest @ ..] => control::start(&env, &own(rest)),
        ["busy", name, ..] => i32::from(!control::busy(&env, name)),
        ["busy"] => ac::die("usage: agentctl busy <name>"),
        ["stop", name, ..] => control::stop(name),
        ["stop"] => ac::die("usage: agentctl stop <name>"),
        ["restart", name, ..] => control::restart(&env, name),
        ["restart"] => ac::die("usage: agentctl restart <name>"),
        ["enable", name, ..] => control::switch(name, "yes"),
        ["enable"] => ac::die("usage: agentctl enable <name>"),
        ["disable", name, ..] => control::switch(name, "no"),
        ["disable"] => ac::die("usage: agentctl disable <name>"),
        ["logs", rest @ ..] => control::logs(&env, &own(rest)),
        ["budget", rest @ ..] => control::budget(&env, &own(rest)),
        ["reload", rest @ ..] => reload::reload(&env, rest.first() == Some(&"--if-stale")),
        [verb, ..] => ac::die(&format!("unknown subcommand: {verb} (see 'agentctl help'; the action table's rows run as kblab <noun> <verb>, kblab help lists them)")),
    }
}

fn own(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

/// Print each line to stdout, stopping quietly on a closed pipe; exit 0.
fn print_lines<I: IntoIterator<Item = String>>(lines: I) -> i32 {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    for l in lines {
        if writeln!(out, "{l}").is_err() {
            break;
        }
    }
    0
}

/// The read verbs: what a runner is, and whether it may start.
fn read(env: &Env, a: &[&str]) -> i32 {
    match a {
        ["list"] => print_lines(list::plain(env)),
        ["list", "--md"] => print_lines(list::md(env)),
        ["list", "--rows"] => print_lines(list::rows(env)),
        ["list", "--json"] => print_lines([list::json(env)]),
        ["list", ..] => ac::die("usage: agentctl list [--md|--rows|--json]"),
        ["status", name, ..] => status(env, name),
        ["status"] => ac::die("usage: agentctl status <name>"),
        ["skill", "--dangling"] => dangling(env),
        ["skill", name, ..] => match conf::load(env, name) {
            Ok(agent) => print_lines([agent.get("SKILL").to_string()]),
            Err(e) => {
                eprintln!("{e}");
                ac::die(&format!("cannot read agent: {name}"))
            }
        },
        ["skill"] => ac::die("usage: agentctl skill <name> | --dangling"),
        ["enabled", name, ..] => enabled(env, name),
        ["enabled"] => ac::die("usage: agentctl enabled <name>"),
        ["stage-free", name, ..] => match unit::stage_held(env, name) {
            Some(h) => {
                eprintln!("{name}: its stage is held ({h}); the start is skipped until the hold is released");
                1
            }
            None => 0,
        },
        ["stage-free"] => ac::die("usage: agentctl stage-free <name>"),
        ["liveness"] | ["liveness", "--peek"] => {
            let (lines, rc) = liveness::liveness(env, a.len() > 1);
            print_lines(lines);
            rc
        }
        ["liveness", ..] => ac::die("usage: agentctl liveness [--peek]"),
        ["catch-up"] => liveness::catch_up(env),
        _ => ac::die("usage: agentctl catch-up"),
    }
}

/// The unit's start check: 0 when the runner is on; 1, with the switch named, when it is off or its
/// override is malformed.
fn enabled(env: &Env, name: &str) -> i32 {
    match env.enabled(name).as_str() {
        "no" => {
            eprintln!("{name} is off (ENABLED=no); agentctl enable {name} turns it on");
            1
        }
        "invalid" => {
            eprintln!("{name}: its runner.{name}.ENABLED override is malformed (settings end runner.{name}.ENABLED)");
            1
        }
        _ => 0,
    }
}

/// Each runner whose SKILL resolves to nothing, as `<runner> SKILL=<name>`; exit 1 when there is one
/// (fleet-triage triage --coverage counts these).
fn dangling(env: &Env) -> i32 {
    let bad: Vec<String> = env
        .names()
        .iter()
        .filter_map(|n| {
            let a = conf::load(env, n).ok()?;
            (a.get("SKILL_FOUND") == "no").then(|| format!("{n} SKILL={}", a.get("SKILL")))
        })
        .collect();
    let rc = i32::from(!bad.is_empty());
    print_lines(bad);
    rc
}

/// The last 10 lines of a file that has any, under a header, as `tail -n 10`.
fn tail(head: &str, p: &Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(p) else {
        return Vec::new();
    };
    if bytes.is_empty() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let mut out = vec![String::new(), format!("--- {head} (tail 10) ---")];
    out.extend(
        lines[lines.len().saturating_sub(10)..]
            .iter()
            .map(|l| l.to_string()),
    );
    out
}

/// `agentctl status NAME`: systemd's view of the unit (the envelope), what the runner said it was doing
/// (the payload, the half that answers "on what"), its last verdict with that run's activity line, and
/// the tails of its logs.
fn status(env: &Env, name: &str) -> i32 {
    if !env.conf_path(name).is_file() {
        return ac::die(&format!("no such agent: {name}"));
    }
    let a = conf::load(env, name).ok();
    let field = |k: &str| a.as_ref().map(|a| a.get(k).to_string()).unwrap_or_default();
    let inbox = field("INBOX");
    let mut out = envelope(name, &field("KIND"), &field("DESCRIPTION"));
    out.push(format!("  inbox:    {inbox}"));
    out.extend(payload(env, name));
    out.extend(tail("stdout", &env.log(name, "stdout")));
    out.extend(tail("stderr", &env.log(name, "stderr")));
    if !inbox.is_empty() {
        out.extend(tail(
            "inbox activity",
            &Path::new(&inbox).join("activity.log"),
        ));
    }
    print_lines(out)
}

/// systemd's view of the runner's unit, under its name, kind and purpose.
fn envelope(name: &str, kind: &str, desc: &str) -> Vec<String> {
    let svc = unit::service(name);
    let state = unit::show(&svc, "ActiveState");
    let substate = unit::show(&svc, "SubState");
    let pid = unit::show(&svc, "MainPID");
    let pid = if pid == "0" { String::new() } else { pid };
    let now = agent_core::now();
    let uptime = unit::epoch(&svc, "ExecMainStartTimestamp")
        .filter(|t| now >= *t)
        .map(|t| ac::fmt_dur(now - t));
    let restarts = unit::show(&svc, "NRestarts");
    let result = unit::show(&svc, "Result");
    let lastexit = unit::show(&svc, "ExecMainStatus");
    let nextrun = unit::next_run(name);

    let mut out = vec![format!("{name} [{kind}]")];
    if !desc.is_empty() {
        out.push(format!("  description: {desc}"));
    }
    let shown = if state.is_empty() { "unknown" } else { &state };
    if !substate.is_empty() && substate != state {
        out.push(format!("  state:    {shown} ({substate})"));
    } else {
        out.push(format!("  state:    {shown}"));
    }
    if !pid.is_empty() {
        out.push(format!("  pid:      {pid}"));
    }
    if let Some(u) = uptime {
        out.push(format!("  uptime:   {u}"));
    }
    if !restarts.is_empty() && restarts != "0" {
        out.push(format!("  restarts: {restarts}"));
    }
    if !result.is_empty() && result != "success" {
        out.push(format!("  result:   {result}"));
    }
    if !lastexit.is_empty() && state != "active" && (result != "success" || !pid.is_empty()) {
        out.push(format!("  last_exit: {lastexit}"));
    }
    if !nextrun.is_empty() {
        out.push(format!("  next_run: {nextrun}"));
    }
    out
}

/// What the runner reported it was doing, and its last verdict with that run's activity line.
fn payload(env: &Env, name: &str) -> Vec<String> {
    let mut out = vec![];
    let now = agent_core::now();
    let r_state = env.status_get(name, "state");
    if !r_state.is_empty() {
        let updated = ac::count(&env.status_get(name, "updated"));
        match updated {
            Some(u) => out.push(format!(
                "  reported: {r_state} ({} ago)",
                ac::fmt_dur(now - u)
            )),
            None => out.push(format!("  reported: {r_state}")),
        }
        for (label, k) in [
            ("project:  ", "project"),
            ("item:     ", "item"),
            ("detail:   ", "detail"),
        ] {
            let v = env.status_get(name, k);
            if !v.is_empty() {
                out.push(format!("  {label}{v}"));
            }
        }
    }
    let outcome = std::fs::read_to_string(env.outcome_file(name)).unwrap_or_default();
    let outcome = outcome.trim_end_matches('\n');
    if !outcome.is_empty() {
        let log = std::fs::read(env.state(name, "activity.log")).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        let mark = format!("] outcome={outcome} ");
        let rest = log
            .lines()
            .last()
            .filter(|l| l.starts_with('['))
            .and_then(|l| l.split_once(&mark))
            .map(|(_, r)| r.to_string());
        match rest {
            Some(r) => out.push(format!("  outcome:  {outcome} {r}")),
            None => out.push(format!("  outcome:  {outcome}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::main(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_dies_before_any_unit_is_touched() {
        assert_eq!(code(&["nope"]), 1);
        assert_eq!(code(&["list", "--bogus"]), 1);
        assert_eq!(code(&["stop"]), 1);
        assert_eq!(code(&["busy"]), 1);
        assert_eq!(code(&["catch-up", "x"]), 1);
    }

    #[test]
    fn the_help_is_plain_ascii() {
        assert!(super::HELP.is_ascii());
        assert!(super::HELP.starts_with("agentctl - manage"));
    }
    #[test]
    fn tail_keeps_the_last_ten_lines_under_a_header() {
        let dir = std::env::temp_dir().join(format!("agentctl-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.log");
        let body: String = (1..=12).map(|i| format!("{i}\n")).collect();
        std::fs::write(&f, body).unwrap();
        let out = super::tail("stdout", &f);
        assert_eq!(out[1], "--- stdout (tail 10) ---");
        assert_eq!(out[2], "3");
        assert_eq!(out.len(), 12);
        std::fs::write(&f, "").unwrap();
        assert!(super::tail("stdout", &f).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
