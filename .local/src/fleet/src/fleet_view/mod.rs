//! fleet-view: the headless half of agent-panel, what runs with no terminal (Prefix+C-g).
//!
//! agent-panel sees only agents that own a pane; the agentctl runners, their timers and the
//! sentinel watches run under `systemd --user` with no pane. This lists them, the pending asks,
//! the bench ETAs and the agents in other tmux sessions, as fzf rows `type id target state DISPLAY`
//! (TSV), and every fzf bind calls this binary again with one verb.
//!
//! The roster is the conf dir (`$AGENTCTL_CONF_DIR/*.conf`), never a list here: a conf dropped in
//! is a row. Unit state comes from `systemctl --user show`, whose key=value output survives column
//! changes and stubs cleanly. The only writes are `kblab runner start|stop|restart` and `kblab ask
//! answer`; enable and disable are left out on purpose, they change durable schedule state.

use crate::panel::{self, Palette, G_ATTN as ATTN, G_BUSY as BUSY, G_IDLE as IDLE, G_OK as OK};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PANEL: &str = "fleet-view";
const DOT: &str = " \u{b7} ";

const USAGE: &str = "usage: fleet-view [VERB]
  --list                  every section's rows: asks, bench, runners, watches, agents
  --runners | --watches | --asks | --agents   one section's rows
  --runner-op TYPE OP NAME   kblab runner OP NAME, for a runner row and start|stop|restart only
  --journal NAME          the unit's journal in a tmux window
  --enter TYPE ID TARGET  what Enter means for the row
  --help-view             the key help
  --header-line           the fzf header, stamped with the load time
  (no verb)               open the panel";

const HELP: &str = "fleet \u{2014} headless agents, watches and asks

  nav
    j / k          down / up
    enter          ask: answer it \u{b7} runner: journal \u{b7} watch: edit
                   manifest \u{b7} agent: jump
    r              refresh

  runner  (runner units, roster = ~/.config/agentctl/agents/*.conf)
    s              start
    x              stop
    R              restart
    l              journalctl for the unit

  glyphs
    !  needs you / last run failed      ~  active now
    \u{2713}  healthy                          \u{b7}  idle (normal for a oneshot)
    STALE  watch not polled in 3x its interval: sentinel may be down, the state is old

  enable/disable are deliberately NOT here: they change durable schedule state.
  Edit the unit's .conf instead.

  q / esc        quit";

pub fn cli(args: &[String]) -> i32 {
    panel::ensure_local_bin();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let arg = |i: usize| a.get(i).copied().unwrap_or("");
    let v = View::new();
    match arg(0) {
        "--list" => crate::out(&v.list()),
        "--runners" => crate::out(&v.runners()),
        "--watches" => crate::out(&v.watches()),
        "--asks" => crate::out(&v.asks()),
        "--agents" => crate::out(&v.agents()),
        "--runner-op" => runner_op(arg(1), arg(2), arg(3)),
        "--journal" => journal(arg(1)),
        "--enter" => enter(arg(1), arg(2), arg(3)),
        "--help-view" => println!("{HELP}"),
        "--header-line" => println!("{}", header_line()),
        "" => return pick(&v),
        "-h" | "--help" => println!("{USAGE}"),
        other => return crate::die(PANEL, &format!("unknown verb: {other} (try --help)")),
    }
    0
}

/// What every section reads: the palette, the clock and the data roots.
struct View {
    c: Palette,
    now: i64,
    conf_dir: PathBuf,
    state_dir: PathBuf,
}

impl View {
    fn new() -> View {
        let home = fleet_base::var("HOME");
        View {
            c: panel::palette(),
            now: agent_core::now(),
            conf_dir: crate::var_or(
                "AGENTCTL_CONF_DIR",
                &format!("{home}/.config/agentctl/agents"),
            )
            .into(),
            state_dir: crate::var_or(
                "AGENTCTL_STATE_DIR",
                &format!("{home}/.local/state/agentctl"),
            )
            .into(),
        }
    }

    fn list(&self) -> String {
        [
            self.asks(),
            self.bench(),
            self.runners(),
            self.watches(),
            self.agents(),
        ]
        .concat()
    }

    fn head(&self, title: &str) -> String {
        let on = if self.c.off.is_empty() {
            ""
        } else {
            "\x1b[1;37m"
        };
        row(
            "head",
            "",
            "",
            "",
            &format!(
                "{on}\u{2500}\u{2500} {title} \u{2500}\u{2500}{}",
                self.c.off
            ),
        )
    }

    fn hint(&self, text: &str) -> String {
        row(
            "hint",
            "",
            "",
            "",
            &format!("{}  {text}{}", self.c.dim, self.c.off),
        )
    }

    /// An epoch's age, `-` for no number and `0s` for one in the future.
    fn age(&self, then: &str) -> String {
        match then.trim().parse::<i64>() {
            Ok(t) if agent_core::digits(then.trim()) => {
                agent_core::fmt::dur_secs((self.now - t).max(0) as f64)
            }
            _ => "-".into(),
        }
    }

    fn runners(&self) -> String {
        let c = &self.c;
        let mut out = self.head(&format!("runners{DOT}agentctl"));
        let names = conf_names(&self.conf_dir, "conf");
        for name in &names {
            let svc = format!("agentctl@{name}.service");
            let u = units(&svc, &format!("agentctl-{name}.timer"));
            let get = |k: &str| u.get(k).map_or("", String::as_str);
            let state = Some(get("ActiveState"))
                .filter(|s| !s.is_empty())
                .unwrap_or("unknown");
            let (rc, started, next) = (
                get("ExecMainStatus"),
                get("ActiveEnterTimestamp"),
                get("NextElapseUSecRealtime"),
            );
            let status = std::fs::read_to_string(self.state_dir.join(name).join("status"))
                .unwrap_or_default();
            let st = |k: &str| status_get(&status, k);
            let failed = !rc.is_empty() && rc != "0";
            let (glyph, col) = runner_glyph(c, st("state"), state, failed);
            let mut detail = if state == "active" && !started.is_empty() {
                format!(
                    "up {}",
                    self.age(&unix(started).map(|t| t.to_string()).unwrap_or_default())
                )
            } else if !next.is_empty() {
                format!(
                    "next {}",
                    unix(next)
                        .map(fleet_base::clock::local_hm)
                        .unwrap_or_default()
                )
            } else {
                String::new()
            };
            if failed {
                detail = if detail.is_empty() {
                    format!("exit {rc}")
                } else {
                    format!("{detail}{DOT}exit {rc}")
                };
            }
            let act = if !st("item").is_empty() {
                let mut a = clip(st("item"), 42);
                if !st("updated").is_empty() {
                    a = format!("{a} {} ago", self.age(st("updated")));
                }
                a
            } else {
                let log = std::fs::read_to_string(self.state_dir.join(name).join("activity.log"))
                    .unwrap_or_default();
                clip(strip_stamp(log.lines().last().unwrap_or("")), 42)
            };
            let disp = format!(
                "  {col}{glyph} {name:<16}{off} {dim}{:<18}{off} {dim}{:<14}{off} {dim}{act}{off}",
                or_dash(&detail),
                or_dash(st("project")),
                off = c.off,
                dim = c.dim
            );
            out += &row("runner", name, &svc, state, &disp);
        }
        if names.is_empty() {
            out += &self.hint(&format!("no agentctl confs in {}", self.conf_dir.display()));
        }
        out
    }

    fn watches(&self) -> String {
        let c = &self.c;
        let mut out = self.head(&format!("watches{DOT}sentinel"));
        let dir = agent_core::store::env_dir("WATCH_DIR", "watches");
        let wstate = agent_core::paths::home_state_dir("WATCH_STATE_DIR", "watch-companion");
        let names = conf_names(&dir, "yaml");
        for name in &names {
            let y = dir.join(format!("{name}.yaml"));
            let read = |ext: &str| {
                std::fs::read_to_string(wstate.join(format!("{name}.{ext}"))).unwrap_or_default()
            };
            let state = Some(read("state").trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or("unknown".into());
            let lastrun = read("lastrun").trim().to_string();
            let manifest = std::fs::read_to_string(&y).ok();
            let desc = yaml_desc(manifest.as_deref().unwrap_or(""));
            let (mut glyph, mut col) = match state.as_str() {
                "OK" => (OK, c.sel),
                "TRIP" => (ATTN, c.err),
                "ERROR" => (ATTN, c.inp),
                _ => (IDLE, c.dim),
            };
            let flag = freshness(manifest.is_some().then_some(&y), &lastrun, self.now)
                .map_or(String::new(), |f| format!(" {}{f}{}", c.inp, c.off));
            if !flag.is_empty() && state == "OK" {
                (glyph, col) = (ATTN, c.inp);
            }
            let what = clip(if desc.is_empty() { name } else { &desc }, 52);
            let disp = format!(
                "  {col}{glyph} {name:<24}{off} {col}{state:<5}{off} {dim}{what}{DOT}{} ago{off}{flag}",
                self.age(&lastrun),
                off = c.off,
                dim = c.dim
            );
            out += &row("watch", name, &y.display().to_string(), &state, &disp);
        }
        if names.is_empty() {
            out += &self.hint(&format!("no watches in {}", dir.display()));
        }
        out
    }

    fn asks(&self) -> String {
        let c = &self.c;
        let mut out = self.head(&format!("asks{DOT}waiting on you"));
        if crate::which("kblab").is_none() {
            return out + &self.hint("kblab not on PATH");
        }
        let text = stdout(Command::new("kblab").args(["ask", "list", "--all", "--pending"]));
        if text.is_empty() {
            return out + &self.hint("nothing pending");
        }
        for l in text.lines().filter(|l| !fleet_base::field(l, 0).is_empty()) {
            let f = |i| fleet_base::field(l, i);
            let kind = if f(4).is_empty() { "question" } else { f(4) };
            let opts = if f(6).is_empty() {
                String::new()
            } else {
                format!("[{}]", f(6))
            };
            let q: String = f(5).chars().take(58).collect();
            let disp = format!(
                "  {}{ATTN} {:<14}{off} {off}{q}{off} {}{opts}{off}",
                c.inp,
                f(1),
                c.dim,
                off = c.off
            );
            out += &row("ask", f(0), f(1), kind, &disp);
        }
        out
    }

    /// Interactive agent panes outside the session you are in; agent-panel owns the pane join.
    fn agents(&self) -> String {
        let c = &self.c;
        let mut out = self.head(&format!("agents{DOT}other sessions"));
        if crate::which("agent-panel").is_none() {
            return out + &self.hint("agent-panel not built");
        }
        let here = here_session();
        let text = stdout(Command::new("agent-panel").arg("list"));
        if text.is_empty() {
            return out + &self.hint("no live agent panes");
        }
        // The glyph is live activity; the bucket is the session's delivery state, read by target
        // from the fleet state document, never derived here (.local/src/docs/fleet-states.md).
        let doc = std::fs::read_to_string(agent_core::paths::state_dir(
            "FLEET_STATE_FILE",
            "fleet/state.json",
        ))
        .unwrap_or_default();
        let parsed = fleet_base::json::parse(&doc);
        let buckets = buckets(parsed.as_ref());
        let mut any = false;
        for l in text.lines() {
            let (target, glyph, project) = (
                fleet_base::field(l, 0),
                fleet_base::field(l, 1),
                fleet_base::field(l, 2),
            );
            if target.is_empty()
                || (!here.is_empty() && target.split(':').next() == Some(here.as_str()))
            {
                continue;
            }
            any = true;
            let col = match glyph {
                ATTN => c.inp,
                BUSY => c.sel,
                _ => c.dim,
            };
            let b = buckets
                .get(target)
                .copied()
                .filter(|b| !b.is_empty())
                .unwrap_or("-");
            let bcol = if matches!(b, "NEEDS" | "STALLED") {
                c.inp
            } else {
                c.dim
            };
            let summary: String = fleet_base::field(l, 3).chars().take(44).collect();
            let disp = format!(
                "  {col}{glyph} {target:<18}{off} {bcol}{b:<8}{off} {dim}{project:<14}{off} {dim}{summary}{off}",
                off = c.off,
                dim = c.dim
            );
            out += &row("agent", target, target, glyph, &disp);
        }
        if !any {
            out += &self.hint("every live agent is in this session");
        }
        out
    }

    /// fleet-bench's headline, the vitals line and one ETA per session, model-free and fast.
    fn bench(&self) -> String {
        let mut out = self.head("bench \u{b7} ETAs from measured phase times");
        if crate::which("kblab").is_none() {
            return out + &self.hint("kblab not on PATH");
        }
        let headline = stdout(Command::new("kblab").args(["bench", "headline"]));
        if !headline.trim().is_empty() {
            out += &self.hint(headline.trim_end());
        }
        let vitals = stdout(Command::new("hub").arg("vitals").env("PROM_TIMEOUT", "2"));
        if let Some(l) = vitals.lines().next().filter(|l| !l.is_empty()) {
            out += &self.hint(&format!("vitals: {l}"));
        }
        let eta = stdout(Command::new("kblab").args(["bench", "eta"]));
        let lines: Vec<&str> = eta.lines().filter(|l| !l.is_empty()).collect();
        for l in &lines {
            out += &self.hint(l);
        }
        if lines.is_empty() {
            out += &self.hint("no sample yet");
        }
        out
    }
}

/// A runner's glyph and colour: what it reports outranks its unit, whose state is the fallback
/// for a runner that reports nothing (a setsid runner is `working` with its unit inactive).
fn runner_glyph<'a>(
    c: &'a Palette,
    reported: &str,
    unit: &str,
    failed: bool,
) -> (&'static str, &'a str) {
    match reported {
        "error" => (ATTN, c.err),
        "blocked" => (ATTN, c.inp),
        "working" => (BUSY, c.sel),
        _ if unit == "active" => (BUSY, c.sel),
        _ if failed => (ATTN, c.err),
        _ => (IDLE, c.dim),
    }
}

fn row(kind: &str, id: &str, target: &str, state: &str, display: &str) -> String {
    format!("{kind}\t{id}\t{target}\t{state}\t{display}\n")
}

fn or_dash(s: &str) -> &str {
    if s.is_empty() {
        "-"
    } else {
        s
    }
}

/// A command's stdout, empty when it fails to start; stderr dropped.
fn stdout(cmd: &mut Command) -> String {
    fleet_base::code_and_out(cmd.stderr(Stdio::null())).1
}

/// The sorted stems of the files in `dir` named `<stem>.<ext>`.
fn conf_names(dir: &Path, ext: &str) -> Vec<String> {
    let stem = |p: &PathBuf| {
        let n = p.file_name()?.to_str()?;
        p.is_file()
            .then_some(agent_core::paths::strip_suffix(n, ext)?.to_string())
    };
    agent_core::paths::files_named(dir, |n| agent_core::paths::strip_suffix(n, ext).is_some())
        .iter()
        .filter_map(stem)
        .collect()
}

/// The service's and the timer's properties from one `systemctl --user show`, timestamps as `@epoch`.
fn units(svc: &str, timer: &str) -> HashMap<String, String> {
    let mut cmd = Command::new("systemctl");
    cmd.args(["--user", "show", "--timestamp=unix", svc, timer]);
    for p in [
        "ActiveState",
        "ExecMainStatus",
        "ActiveEnterTimestamp",
        "NextElapseUSecRealtime",
    ] {
        cmd.args(["-p", p]);
    }
    let text = stdout(&mut cmd);
    let mut blocks = text.split("\n\n");
    let mut m = HashMap::new();
    for (block, keys) in [blocks.next(), blocks.next()].into_iter().zip([
        &["ActiveState", "ExecMainStatus", "ActiveEnterTimestamp"][..],
        &["NextElapseUSecRealtime"][..],
    ]) {
        for l in block.unwrap_or("").lines() {
            if let Some((k, v)) = l.split_once('=').filter(|(k, _)| keys.contains(k)) {
                m.insert(k.to_string(), v.to_string());
            }
        }
    }
    m
}

/// A `--timestamp=unix` value (`@1767100000`) as an epoch; None for `n/a` or empty.
fn unix(v: &str) -> Option<i64> {
    v.strip_prefix('@')?.parse().ok()
}

/// The first `key=value` of a runner's status file.
fn status_get<'a>(status: &'a str, key: &str) -> &'a str {
    status
        .lines()
        .find_map(|l| l.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
        .unwrap_or("")
}

/// An activity log line without its leading `[stamp] `.
fn strip_stamp(l: &str) -> &str {
    match l.find("] ") {
        Some(i) if l.starts_with('[') => &l[i + 2..],
        _ => l,
    }
}

/// `s` cut to `w` characters, the last an ellipsis when it was longer.
fn clip(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        return s.to_string();
    }
    let head: String = s.chars().take(w.saturating_sub(1)).collect();
    format!("{head}\u{2026}")
}

/// A watch manifest's `description:`, inline or a block scalar joined into one line.
fn yaml_desc(manifest: &str) -> String {
    let mut block: Option<Vec<&str>> = None;
    for l in manifest.lines() {
        if let Some(parts) = block.as_mut() {
            if l.starts_with(|c: char| !c.is_whitespace()) {
                break;
            }
            parts.push(l.trim_start());
        } else if let Some(rest) = l.strip_prefix("description:") {
            let v = rest.trim();
            let marker = v.is_empty()
                || (v.len() <= 2
                    && v.starts_with(['|', '>'])
                    && v[1..].chars().all(|c| c == '-' || c == '+'));
            if !marker {
                return rest.trim_start().to_string();
            }
            block = Some(Vec::new());
        }
    }
    block.map(|p| p.join(" ")).unwrap_or_default()
}

/// A tmux window running `cmd`, the popup left as it is.
fn window(cmd: &str) {
    let mut c = Command::new("tmux");
    c.args(["new-window", cmd])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = fleet_base::status(&mut c);
}

/// `kblab runner OP NAME`, for a runner row only: a run row's id is no roster name.
fn runner_op(kind: &str, op: &str, name: &str) {
    if kind != "runner"
        || name.is_empty()
        || !matches!(op, "start" | "stop" | "restart")
        || crate::which("kblab").is_none()
    {
        return;
    }
    let mut c = Command::new("kblab");
    c.args(["runner", op, name, "--yes"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = fleet_base::status(&mut c);
}

fn journal(name: &str) {
    if name.is_empty() {
        return;
    }
    let unit = crate::quoted(&format!("agentctl@{name}.service"));
    window(&format!(
        "journalctl --user -u {unit} -e -n 200 || journalctl --user -u {unit}"
    ));
}

fn enter(kind: &str, id: &str, target: &str) {
    match kind {
        "ask" => {
            let q = crate::quoted(id);
            window(&format!("kblab ask file {q}; kblab ask answer {q}"));
        }
        "watch" if Path::new(target).is_file() => {
            window(&format!("nvim {}", crate::quoted(target)))
        }
        "runner" => journal(id),
        "agent" => {
            let _ = fleet_base::status(Command::new("agent-panel").args(["jump", target]));
        }
        _ => {}
    }
}

/// The fzf header, re-read on every load so a view left open shows when its rows were read.
fn header_line() -> String {
    let t = fleet_base::clock::local_clock(agent_core::now());
    format!(
        "loaded {t}{DOT}r refresh{DOT}enter act{DOT}s/x/R start/stop/restart{DOT}l logs{DOT}? keys"
    )
}

fn pick(v: &View) -> i32 {
    if crate::which("fzf").is_none() {
        println!("fzf not found on PATH");
        return 1;
    }
    let me = panel::me(PANEL);
    let mut args: Vec<String> = panel::FZF_BASE.iter().map(|s| s.to_string()).collect();
    args.extend(["--no-input", "--with-nth=5..", "--prompt=search > "].map(String::from));
    args.push(format!("--header={}", header_line()));
    let skip = "[ {1} = head ] && echo";
    for b in [
        format!("?:execute({me} --help-view | less -R)"),
        format!("j:down+transform:{skip} down"),
        format!("k:up+transform:{skip} up"),
        format!("load:transform-header({me} --header-line)+transform:{skip} down"),
        "q:abort".into(),
        format!("r:reload({me} --list)"),
        format!("enter:execute-silent({me} --enter {{1}} {{2}} {{3}})+reload({me} --list)"),
        format!("s:execute-silent({me} --runner-op {{1}} start {{2}})+reload({me} --list)"),
        format!("x:execute-silent({me} --runner-op {{1}} stop {{2}})+reload({me} --list)"),
        format!("R:execute-silent({me} --runner-op {{1}} restart {{2}})+reload({me} --list)"),
        format!("l:execute-silent({me} --journal {{2}})"),
    ] {
        args.push(format!("--bind={b}"));
    }
    let mut cmd = Command::new("fzf");
    cmd.args(&args).stdin(Stdio::piped()).stdout(Stdio::null());
    match fleet_base::spawn(&mut cmd) {
        Ok(mut child) => {
            if let Some(mut w) = child.stdin.take() {
                let _ = std::io::Write::write_all(&mut w, v.list().as_bytes());
            }
            let _ = child.wait();
            0
        }
        Err(e) => {
            panel::warn(PANEL, &format!("fzf: {e}"));
            1
        }
    }
}

/// A watch's freshness flag: STALE past three intervals, UNKNOWN when its manifest cannot be read
/// (neither fresh nor stale, so an unreadable OK is not shown healthy, ar-8863), else none.
fn freshness(manifest: Option<&Path>, lastrun: &str, now: i64) -> Option<&'static str> {
    match manifest {
        None => Some("freshness UNKNOWN"),
        Some(m) => {
            crate::bench::watch::is_stale(&m.to_string_lossy(), lastrun, now).then_some("STALE")
        }
    }
}

/// The tmux session you are in, as agent-panel's targets name it: <socket>/<session>.
fn here_session() -> String {
    let tmux = |f: &str| {
        stdout(Command::new("tmux").args(["display-message", "-p", f]))
            .trim()
            .to_string()
    };
    let (sock, sess) = (tmux("#{socket_path}"), tmux("#{session_name}"));
    match (sock.rsplit('/').next(), sess.is_empty()) {
        (Some(s), false) if !sock.is_empty() => format!("{s}/{sess}"),
        _ => sess,
    }
}

/// Each session's bucket by target, from the fleet state document.
fn buckets(doc: Option<&fleet_base::json::Value>) -> HashMap<&str, &str> {
    doc.map(|v| {
        v.at("sessions")
            .items()
            .iter()
            .map(|s| {
                (
                    fleet_base::json::field(s, "target"),
                    fleet_base::json::field(s, "bucket"),
                )
            })
            .collect()
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreadable_manifest_is_unknown_not_fresh_and_an_old_poll_is_stale() {
        let y = std::env::temp_dir().join(format!("fleet-view-watch-{}.yaml", std::process::id()));
        std::fs::write(&y, "interval: 60s\n").unwrap();
        let got = [
            freshness(None, "100", 200),
            freshness(Some(&y), "100", 200),
            freshness(Some(&y), "100", 100 + 181),
        ];
        std::fs::remove_file(&y).unwrap();
        // 181s is stale only by this manifest's 60s interval, not by the default one.
        assert_eq!(got, [Some("freshness UNKNOWN"), None, Some("STALE")]);
    }

    fn view(now: i64) -> View {
        View {
            c: Palette {
                sel: "S",
                inp: "I",
                err: "E",
                dim: "D",
                bold: "",
                faint: "",
                off: "O",
            },
            now,
            conf_dir: PathBuf::new(),
            state_dir: PathBuf::new(),
        }
    }

    #[test]
    fn a_row_is_five_tab_fields_with_the_display_last() {
        assert_eq!(
            row("runner", "alpha", "svc", "active", "shown"),
            "runner\talpha\tsvc\tactive\tshown\n"
        );
        assert_eq!(
            row("runner", "a b", "t", "s", "x")
                .trim_end()
                .split('\t')
                .count(),
            5
        );
    }

    #[test]
    fn head_and_hint_rows_carry_no_id_so_no_verb_acts_on_them() {
        let v = view(0);
        for r in [v.head("runners"), v.hint("nothing")] {
            let f: Vec<&str> = r.trim_end().split('\t').collect();
            assert_eq!(f.len(), 5);
            assert!(f[1].is_empty() && f[2].is_empty() && f[3].is_empty());
        }
        assert!(v.head("x").starts_with("head\t"));
        assert!(v.hint("nothing").ends_with("D  nothingO\n"));
    }

    #[test]
    fn age_reads_every_scale_and_a_dash_for_no_number() {
        let v = view(1_000_000);
        assert_eq!(v.age("999955"), "45s");
        assert_eq!(v.age(&(1_000_000 - 36 * 60).to_string()), "36m");
        assert_eq!(v.age(&(1_000_000 - 2 * 3600).to_string()), "2h00m");
        assert_eq!(
            v.age(&(1_000_000 - 3 * 86400 - 4 * 3600).to_string()),
            "3d4h"
        );
        assert_eq!(v.age(""), "-");
        assert_eq!(v.age("soon"), "-");
        assert_eq!(v.age("-5"), "-");
        assert_eq!(v.age("2000000"), "0s", "a future stamp clamps to zero");
    }

    #[test]
    fn clip_keeps_a_short_string_and_ellipsizes_a_long_one() {
        assert_eq!(clip("short", 10), "short");
        assert_eq!(clip("exactly10!", 10), "exactly10!");
        assert_eq!(clip("abcdefghijkl", 5), "abcd\u{2026}");
    }

    #[test]
    fn yaml_desc_reads_inline_folded_and_literal_descriptions() {
        assert_eq!(
            yaml_desc("name: x\ndescription: one line\ninterval: 5m\n"),
            "one line"
        );
        assert_eq!(
            yaml_desc("description: >-\n  folded across\n  two lines\ninterval: 5m\n"),
            "folded across two lines"
        );
        assert_eq!(yaml_desc("description: |\n  literal\n"), "literal");
        assert_eq!(
            yaml_desc("description:\n  no marker\n  still joined\nnext: 1\n"),
            "no marker still joined"
        );
        assert_eq!(yaml_desc("name: x\ninterval: 5m\n"), "");
        assert_eq!(
            yaml_desc("description: >\nnext: key\n"),
            "",
            "a block ends at the next key"
        );
    }

    #[test]
    fn the_roster_is_the_conf_files_by_stem() {
        let d = std::env::temp_dir().join(format!("fleet-view-{}", std::process::id()));
        std::fs::create_dir_all(d.join("dir.conf")).unwrap();
        for f in ["beta.conf", "alpha.conf", "notes.txt", "a b.conf"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        assert_eq!(conf_names(&d, "conf"), ["a b", "alpha", "beta"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn status_and_stamp_helpers() {
        assert_eq!(
            status_get("state=working\nitem=ar-1\nitem=ar-2\n", "item"),
            "ar-1"
        );
        assert_eq!(status_get("state=working\n", "project"), "");
        assert_eq!(
            strip_stamp("[2026-12-30 07:00] ran the roll"),
            "ran the roll"
        );
        assert_eq!(strip_stamp("no stamp here"), "no stamp here");
        assert_eq!(unix("@1767100000"), Some(1_767_100_000));
        assert_eq!(unix("n/a"), None);
    }

    #[test]
    fn a_reported_state_outranks_the_unit_and_none_falls_back_to_it() {
        let c = view(0).c;
        assert_eq!(
            runner_glyph(&c, "working", "inactive", false),
            (BUSY, "S"),
            "setsid runner"
        );
        assert_eq!(runner_glyph(&c, "blocked", "active", false), (ATTN, "I"));
        assert_eq!(runner_glyph(&c, "error", "active", false), (ATTN, "E"));
        assert_eq!(
            runner_glyph(&c, "idle", "inactive", false),
            (IDLE, "D"),
            "idle raises nothing"
        );
        assert_eq!(runner_glyph(&c, "", "active", false), (BUSY, "S"));
        assert_eq!(runner_glyph(&c, "", "inactive", false), (IDLE, "D"));
        assert_eq!(
            runner_glyph(&c, "", "failed", true),
            (ATTN, "E"),
            "a non-zero exit"
        );
    }

    #[test]
    fn help_and_header_are_plain_text_naming_every_key() {
        for k in ["j / k", "enter", "s ", "x ", "R ", "l ", "STALE", "q / esc"] {
            assert!(HELP.contains(k), "{k}");
        }
        let h = header_line();
        assert!(h.starts_with("loaded ") && h.contains("s/x/R start/stop/restart"));
    }
}
