//! agentctl's unit verbs: `start`, `busy`, `stop`, `restart`, `enable`, `disable`, `logs` and `budget`.
//! Each drives the runner's systemd unit (`agentctl@<name>.service`) or its switch and caps; `reload`
//! (the timers) is [`super::reload`].

use super::{conf, die, unit, Env};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// How old a start's unread arguments may be before a second start with arguments may replace them.
/// A queued start reads its arguments within seconds; a minute covers a slow manager.
const ARGS_PENDING_S: i64 = 60; // mechanism: how stale an unread argument file is, not an operator choice

/// `systemctl --user ARGS` with its output shown, and its exit code.
fn systemctl(args: &[&str]) -> i32 {
    fleet_base::status(Command::new("systemctl").arg("--user").args(args))
        .map_or(1, |s| s.code().unwrap_or(1))
}

/// The conf's KIND, empty when it does not load.
fn kind(env: &Env, name: &str) -> String {
    conf::load(env, name)
        .map(|a| a.get("KIND").to_string())
        .unwrap_or_default()
}

/// Err unless NAME has a conf a hand start may start: a KIND=call conf is started by its caller.
fn startable(env: &Env, name: &str) -> Result<(), String> {
    if !env.conf_path(name).is_file() {
        return Err(format!("no such agent: {name}"));
    }
    if kind(env, name) == "call" {
        return Err(format!(
            "{name} is KIND=call: its caller starts it (agentctl-run --agent {name})"
        ));
    }
    Ok(())
}

/// True while a run of NAME is in flight: active, starting, reloading, or stopping before its stop
/// report ran. A unit still deactivating once its stop report wrote this invocation's mark is free:
/// its arguments are gone and systemd queues a start behind the stop (ar-12166).
pub(crate) fn busy(env: &Env, name: &str) -> bool {
    match unit::of(name, "ActiveState").as_str() {
        "active" | "activating" | "reloading" => true,
        "deactivating" => {
            let inv = unit::of(name, "InvocationID");
            inv.is_empty()
                || super::read_trim(&env.state(name, "stopped")).as_deref() != Some(inv.as_str())
        }
        _ => false,
    }
}

/// Write a start's arguments, one a line, unless a run or an unread start would lose them.
fn write_args(env: &Env, name: &str, args: &[String]) -> Result<(), String> {
    if let Some(a) = args.iter().find(|a| a.contains('\n')) {
        return Err(format!("an argument holds a line break: {a}"));
    }
    if busy(env, name) {
        return Err(format!(
            "{name} is running: a start with arguments waits for its run to end"
        ));
    }
    let f = env.state(name, "args");
    if f.exists() && fleet_base::clock::now() - super::mtime(&f).unwrap_or(0) < ARGS_PENDING_S {
        return Err(format!("{name} has a start's arguments not yet read (under {ARGS_PENDING_S}s old): a start with arguments waits for it"));
    }
    let text: String = args.iter().map(|a| format!("{a}\n")).collect();
    fs::create_dir_all(env.state_dir.join(name))
        .and_then(|()| fs::write(&f, text))
        .map_err(|_| format!("cannot write {}", f.display()))
}

/// `start NAME [--no-block] [-- ARGS]`: --no-block queues the start and returns (agent-ask's held
/// start); without it, start returns when the run ends. ARGS are this run's own (a queued job item's),
/// read by the runner with proof_start_args and removed by its stop report. A runner holds one run at a
/// time, so a start with arguments is refused while the unit runs or a start's arguments are unread.
pub(crate) fn start(env: &Env, args: &[String]) -> i32 {
    const USE: &str = "usage: agentctl start <name> [--no-block] [-- args...]";
    let Some((name, rest)) = args.split_first() else {
        return die(USE);
    };
    let (mut block, mut run_args) = (false, Vec::new());
    let mut it = rest.iter();
    while let Some(w) = it.next() {
        match w.as_str() {
            "--no-block" => block = true,
            "--" => run_args = it.by_ref().cloned().collect(),
            _ => return die(USE),
        }
    }
    if let Err(e) = startable(env, name).and_then(|()| {
        if run_args.is_empty() {
            Ok(())
        } else {
            write_args(env, name, &run_args)
        }
    }) {
        return die(&e);
    }
    let svc = unit::service(name);
    let mut cmd = vec!["start"];
    if block {
        cmd.push("--no-block");
    }
    cmd.push(&svc);
    let rc = systemctl(&cmd);
    if rc != 0 && !run_args.is_empty() {
        // A start that never ran leaves its arguments unread: the next would wait behind them.
        let _ = fs::remove_file(env.state(name, "args"));
    }
    rc
}

pub(crate) fn stop(name: &str) -> i32 {
    systemctl(&["stop", &unit::service(name)])
}

pub(crate) fn restart(env: &Env, name: &str) -> i32 {
    match startable(env, name) {
        Ok(()) => systemctl(&["restart", &unit::service(name)]),
        Err(e) => die(&e),
    }
}

/// The sibling `settings` tool of this checkout, the one writer of an override.
fn settings_bin() -> Result<PathBuf, String> {
    fleet_base::checkout::local().map(|l| l.join("bin/settings"))
}

/// Run `settings ARGS` quietly; Err with `fail` when it does not succeed.
fn settings(args: &[&str], fail: &str) -> Result<(), String> {
    let bin = settings_bin()?;
    let ok = fleet_base::status(
        Command::new(bin)
            .args(args)
            .stdout(std::process::Stdio::null()),
    )
    .is_ok_and(|s| s.success());
    ok.then_some(()).ok_or_else(|| fail.to_string())
}

/// Set the runner's `runner.<name>.ENABLED` setting to `want`: the setting, not the conf, switches a
/// runner (the conf is a tracked file a switch must not dirty). A switch back to the conf's own value
/// ends the override instead of leaving a standing one equal to the default.
fn set_enabled(env: &Env, name: &str, want: &str) -> Result<(), String> {
    let key = format!("runner.{name}.ENABLED");
    let conf = env.conf_path(name);
    if !conf.is_file() {
        return Err(format!("no such agent: {name}"));
    }
    let s = &env.settings;
    if !s.has(&key) {
        let reg =
            crate::env_set("SETTINGS_REGISTRY").unwrap_or_else(|| "the settings registry".into());
        return Err(format!(
            "{key} is not a setting: {reg} cannot be read, or has no runner conf"
        ));
    }
    let def = agent_core::settings::conf_enabled(&conf);
    let def = if def.is_empty() { "yes" } else { def.as_str() };
    let src = s.source(&key).unwrap_or_default();
    let now = s.get(&key).unwrap_or_default();
    // a timed window beats any standing value, so nothing written now would take effect
    if src.starts_with("window") && now != want {
        return Err(format!("{key} is held at {now} by a window (settings lists it; settings end {key} @<from>), so {want} would change nothing"));
    }
    if def == want && src == "override" {
        settings(&["end", &key], &format!("could not end the {key} override"))?;
    } else if def != want || src != "default" {
        settings(&["set", &key, want], &format!("could not set {key}"))?;
    }
    let got = Env::from_env().settings.get(&key).unwrap_or_default();
    if got != want {
        return Err(format!("{key} is {got}, not {want}: a window holds it (settings lists it; settings end {key} <from>)"));
    }
    Ok(())
}

/// The `agent-hold list` line (`resource<TAB>since<TAB>by<TAB>reason`) of the first hold whose
/// resource is NAME or whose reason names it as a word, the way a session's preflight scopes a hold
/// by the names in it.
fn hold_naming(list: &str, name: &str) -> Option<String> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    list.lines()
        .find(|l| {
            let mut f = l.split('\t');
            let res = f.next().unwrap_or("");
            let reason = f.nth(2).unwrap_or("");
            res == name || reason.split(|c| !word(c)).any(|w| w == name)
        })
        .map(String::from)
}

/// Err while a hold names NAME: a session enabled inbox-triage over the human's `inbox` hold,
/// which it started before (ar-12550), so enable reads the holds itself. A list that cannot be read
/// stops no enable, as a broken agent-hold stops no start ([`crate::runners_hold::runners_held`]).
fn enable_free(name: &str) -> Result<(), String> {
    let (rc, out) = fleet_base::code_and_out(
        Command::new(crate::runners_hold::hold_bin())
            .arg("list")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
    if rc != 0 {
        eprintln!("agent-hold list failed (exit {rc}); enabling {name} without reading the holds");
        return Ok(());
    }
    match hold_naming(&out, name) {
        Some(l) => {
            let res = l.split('\t').next().unwrap_or("");
            Err(format!("{name} stays off: the {res} hold names it ({}); its setter releases it first (agent-hold release {res})", l.replace('\t', " ")))
        }
        None => Ok(()),
    }
}

/// `enable NAME` / `disable NAME`: the switch, then a reload (whose errors fail neither); enable also
/// starts a persistent runner, and refuses while a hold names the runner.
pub(crate) fn switch(name: &str, want: &str) -> i32 {
    let env = Env::from_env();
    let free = if want == "yes" {
        enable_free(name)
    } else {
        Ok(())
    };
    if let Err(e) = free.and_then(|()| set_enabled(&env, name, want)) {
        return die(&e);
    }
    let env = Env::from_env();
    super::reload::reload(&env, false);
    if want == "yes" && kind(&env, name) == "persistent" {
        return systemctl(&["enable", "--now", &unit::service(name)]);
    }
    0
}

/// `logs NAME [-f]`: the unit's stdout and stderr and its inbox activity log, the last 50 lines of
/// each, or followed.
pub(crate) fn logs(env: &Env, args: &[String]) -> i32 {
    let (mut follow, mut name) = (false, String::new());
    for a in args {
        match a.as_str() {
            "-f" | "--follow" => follow = true,
            o if o.starts_with('-') => return die(&format!("unknown option: {o}")),
            n => name = n.to_string(),
        }
    }
    if name.is_empty() {
        return die("usage: agentctl logs <name> [-f]");
    }
    if !env.conf_path(&name).is_file() {
        return die(&format!("no such agent: {name}"));
    }
    let inbox = conf::load(env, &name)
        .map(|a| a.get("INBOX").to_string())
        .unwrap_or_default();
    let files = [
        env.log(&name, "stdout"),
        env.log(&name, "stderr"),
        PathBuf::from(&inbox).join("activity.log"),
    ];
    for f in &files {
        let made = f
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::OpenOptions::new().create(true).append(true).open(f));
        if let Err(e) = made {
            return die(&format!("cannot open {}: {e}", f.display()));
        }
    }
    let mut cmd = Command::new("tail");
    if follow {
        cmd.arg("-F");
        cmd.args(&files);
        use std::os::unix::process::CommandExt;
        return die(&format!("cannot run tail: {}", cmd.exec()));
    }
    cmd.args(["-n", "50"]).args(&files);
    fleet_base::status(&mut cmd).map_or(1, |s| s.code().unwrap_or(1))
}

/// One `budget` row from the conf's budget keys and calls.jsonl; None for a name with no keys and no
/// call today, which never calls a model.
fn budget_row(benv: &crate::proof::Env, name: &str) -> Option<String> {
    use crate::budget;
    let caps = budget::Caps::of_conf(name);
    let (usd, calls) = budget::spent(name);
    if caps.call.is_empty()
        && caps.day.is_empty()
        && caps.hour.is_empty()
        && usd == "0"
        && calls == 0
    {
        return None;
    }
    let (dcap, hcap) = budget::caps_of(benv, &caps);
    Some(format!(
        "{name:<18} {:>8} {:>16} {:>12}",
        format!("${}", budget::call_cap(&caps.call)),
        format!("${usd} of ${dcap}"),
        format!("{calls} of {hcap}")
    ))
}

/// `budget [NAME raise USD [CALLS]]`: spend against each runner's caps today, or lift one runner's
/// day (and hour) cap for the rest of today; a raise adds to what is already raised today.
pub(crate) fn budget(env: &Env, args: &[String]) -> i32 {
    let benv = crate::proof::Env::from_env();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some((name, rest)) = a.split_first() else {
        println!(
            "{:<18} {:>8} {:>16} {:>12}",
            "NAME", "A CALL", "TODAY", "THIS HOUR"
        );
        for n in env.names() {
            if let Some(r) = budget_row(&benv, &n) {
                println!("{r}");
            }
        }
        return 0;
    };
    let usd_ok = |u: &str| {
        let (w, f) = u.split_once('.').unwrap_or((u, "0"));
        super::count(w).is_some() && super::count(f).is_some()
    };
    let (usd, calls) = match rest {
        ["raise", u] => (*u, "0"),
        ["raise", u, c] => (*u, *c),
        _ => ("", ""),
    };
    if !usd_ok(usd) || super::count(calls).is_none() {
        return die("usage: agentctl budget <name> raise <usd> [calls]");
    }
    if !env.conf_path(name).is_file() {
        return die(&format!("no such agent: {name}"));
    }
    let (have, hc) = crate::budget::raise(&benv, name);
    let day = crate::budget::awk_print(crate::budget::awk_num(&have) + crate::budget::awk_num(usd));
    let hour = super::count(&hc).unwrap_or(0) + super::count(calls).unwrap_or(0);
    let dir = benv.dir(name);
    let wrote = fs::create_dir_all(&dir).and_then(|()| {
        fs::write(
            dir.join("budget-raise"),
            format!("{} {day} {hour}\n", fleet_base::clock::today()),
        )
    });
    if let Err(e) = wrote {
        return die(&format!("cannot write {}: {e}", dir.display()));
    }
    if let Some(r) = budget_row(&benv, name) {
        println!("{r}");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::hold_naming;

    #[test]
    fn a_hold_names_a_runner_by_its_resource_or_a_word_of_its_reason() {
        let list = "cpu\t2026-12-30T08:00:00-0800\tcoordinator\tload is high\n\
                    inbox\t2026-12-30T08:14:56-0800\thuman\tInbox triage stays off; do not enable or restart inbox-triage\n";
        assert!(hold_naming(list, "inbox-triage").is_some_and(|l| l.starts_with("inbox\t")));
        assert!(hold_naming(list, "inbox").is_some());
        // a part of a longer name, or a word of the since or by column, is not the runner
        assert!(hold_naming(list, "inbox-tri").is_none());
        assert!(hold_naming(list, "inbox-plan").is_none());
        assert!(hold_naming(list, "coordinator").is_none());
        assert!(hold_naming("", "inbox-triage").is_none());
    }
}
