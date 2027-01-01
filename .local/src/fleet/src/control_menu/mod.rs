//! control-menu: every waybar chip's hover from the keyboard (Super+A Space, hypr/conf/leader.lua).
//! It holds no list of its own: the chips are modules.registry, what each runs and what a click
//! does is the waybar config (config_json), the window rows are the described exec binds
//! (hypr-binds), the hub rows are `hub tabs`. A click that opens a terminal (`kitty --class C -e
//! CMD`, every hub row) runs CMD in this window and comes back to the list; any other is launched
//! detached and the menu closes.

mod pango;

use crate::panel::{self, shell_word};
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TOOL: &str = "control-menu";
const USAGE: &str = "control-menu                the menu: chips left, the selected chip's tooltip right; Enter is its
                            click, alt-Enter its right-click, ctrl-r re-reads the bar text, Esc closes
control-menu rows [--live]  the list: key, label, and with --live the chip's bar text
control-menu preview <key>  one chip's tooltip as terminal text
control-menu click <key> [left|right] [arg]   run a row: a chip's on-click (or on-click-right),
                            a window row's bind, a hub row's popup
control-menu action <key> [left|right] [arg]  the fzf action for that click
control-menu on <load|ctrl-r|enter|alt-enter>  the fzf actions for that event, by FZF_PROMPT";

// The prompt is the menu's read state, the one thing a key's transform can read back (FZF_PROMPT).
const IDLE: &str = "control> ";
const OPENING: &str = "control opening> ";
const LOADING: &str = "control loading> ";

pub fn cli(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let arg = |i: usize| a.get(i).copied().unwrap_or("");
    let need = |verb: &str| {
        fleet_base::die(
            TOOL,
            &format!("usage: control-menu {verb} <key> [left|right] [arg]"),
        )
    };
    match arg(0) {
        "" | "menu" => menu(),
        "rows" => rows(arg(1) == "--live").map_or_else(
            |e| fleet_base::die(TOOL, &e),
            |r| {
                fleet_base::out(&r);
                0
            },
        ),
        "preview" if !arg(1).is_empty() => preview(arg(1), arg(2)),
        "click" if !arg(1).is_empty() => click(arg(1), arg(2), arg(3)),
        "action" if !arg(1).is_empty() => {
            println!("{}", action(&Menu::load(), arg(1), arg(2), arg(3)));
            0
        }
        "on" if !arg(1).is_empty() => {
            let Some(mark) = fleet_base::env_set("CONTROL_MENU_MARK") else {
                return fleet_base::die(TOOL, "CONTROL_MENU_MARK: set by the menu");
            };
            let ev = Event::from_env();
            // lossy: the mark lives only for this menu, and the press writes it afresh.
            let saved = std::fs::read_to_string(&mark).unwrap_or_default();
            let (text, mark_now) =
                ev.actions(arg(1), &panel::me(TOOL), saved.trim_end_matches('\n'));
            if let Some(m) = mark_now {
                // lossy: the mark lives only for this menu; losing it drops the remembered pick.
                let _ = std::fs::write(&mark, m);
            }
            println!("{text}");
            0
        }
        "config" => {
            let dir = if arg(1).is_empty() {
                conf_dir()
            } else {
                PathBuf::from(arg(1))
            };
            println!("{}", config_json(&dir).to_json());
            0
        }
        "-h" | "--help" => {
            println!("{USAGE}");
            0
        }
        v @ ("preview" | "click" | "action") => need(v),
        _ => {
            eprintln!("usage: control-menu [rows [--live] | preview <key> [arg] | click|action <key> [left|right] [arg] | on <event>]");
            2
        }
    }
}

/// The checkout's `.local`, which holds hypr-binds beside this binary.
fn local() -> PathBuf {
    fleet_base::checkout::local()
        .unwrap_or_else(|_| Path::new(&fleet_base::var("HOME")).join(".local"))
}

fn hub() -> String {
    fleet_base::env_set("HUB")
        .unwrap_or_else(|| format!("{}/.local/bin/hub", fleet_base::var("HOME")))
}

/// The registry and the waybar config (`.config/waybar`: modules.registry, config.base, config.pin-full).
struct Menu {
    registry: PathBuf,
    conf: Value,
}

/// The waybar dir: $XDG_CONFIG_HOME/waybar, else ~/.config/waybar.
fn conf_dir() -> PathBuf {
    fleet_base::env_set("XDG_CONFIG_HOME")
        .map_or_else(
            || Path::new(&fleet_base::var("HOME")).join(".config"),
            PathBuf::from,
        )
        .join("waybar")
}

/// The waybar config as one object of module definitions. The files are JSONC whose every comment
/// is a whole line, so dropping those lines leaves JSON (a URL's // survives); an array file's
/// objects merge in order, a later key winning.
pub fn config_json(dir: &Path) -> Value {
    let mut all: Vec<(String, Value)> = Vec::new();
    for f in ["config.base", "config.pin-full"] {
        let Ok(text) = std::fs::read_to_string(dir.join(f)) else {
            continue;
        };
        let body: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .map(|l| format!("{l}\n"))
            .collect();
        let objs = match json::parse(&body) {
            Some(Value::Arr(a)) => a,
            Some(v) => vec![v],
            None => continue,
        };
        for o in objs {
            if let Value::Obj(kv) = o {
                for (k, v) in kv {
                    json::put_key(&mut all, &k, v);
                }
            }
        }
    }
    Value::Obj(all)
}

impl Menu {
    fn load() -> Menu {
        let dir = conf_dir();
        Menu {
            registry: dir.join("modules.registry"),
            conf: config_json(&dir),
        }
    }

    /// key, label, first module id of each registry row.
    fn chips(&self) -> Vec<(String, String, String)> {
        let text = std::fs::read_to_string(&self.registry).unwrap_or_default();
        text.lines()
            .filter(|l| !matches!(l.trim_start().chars().next(), None | Some('#')))
            .map(|l| {
                let f: Vec<&str> = l.split('|').collect();
                let g = |i: usize| f.get(i).copied().unwrap_or("").to_string();
                let id = g(2).split_whitespace().next().unwrap_or("").to_string();
                (g(0), g(1), id)
            })
            .collect()
    }

    fn id_of(&self, key: &str) -> Option<String> {
        self.chips().into_iter().find(|c| c.0 == key).map(|c| c.2)
    }

    fn field(&self, id: &str, f: &str) -> String {
        json::text_at(self.conf.at(id), f)
    }

    /// The command behind the gate: `.../modules.sh gate <id> <cmd...>` is <cmd...>.
    fn exec(&self, id: &str) -> String {
        ungated(&self.field(id, "exec"))
    }

    /// The command a row's click runs, as written in its source.
    fn command_of(&self, key: &str, side: &str, arg: &str) -> String {
        match key {
            "win" => arg.to_string(),
            "hub" => format!(
                "kitty --class floating-term -e {} --popup --tab {}",
                shell_word(&hub()),
                shell_word(arg)
            ),
            _ => self.field(&self.id_of(key).unwrap_or_default(), click_field(side)),
        }
    }
}

fn click_field(side: &str) -> &'static str {
    if side == "right" {
        "on-click-right"
    } else {
        "on-click"
    }
}

fn ungated(cmd: &str) -> String {
    let Some(i) = cmd.rfind("modules.sh gate ") else {
        return cmd.to_string();
    };
    let rest = &cmd[i + "modules.sh gate ".len()..];
    match rest.split_once(' ') {
        Some((id, tail)) if !id.is_empty() => tail.to_string(),
        _ => cmd.to_string(),
    }
}

/// The CMD of `kitty --class C -e CMD`, the form every terminal dropdown takes; None for anything else.
fn in_place(cmd: &str) -> Option<&str> {
    let rest = cmd.strip_prefix("kitty --class ")?;
    let (class, rest) = rest.split_once(' ')?;
    let inner = rest.strip_prefix("-e ")?;
    (!class.is_empty() && !inner.is_empty() && !cmd.contains('\n')).then_some(inner)
}

fn sh(cmd: &str) -> Command {
    let mut c = Command::new("sh");
    c.args(["-c", cmd]);
    c
}

/// A temp dir removed when dropped: the live read's chip files and the menu's mark.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch, String> {
        let base = fleet_base::env_set("TMPDIR").unwrap_or_else(|| "/tmp".to_string());
        let d = Path::new(&base).join(format!("control-menu.{}", std::process::id()));
        std::fs::create_dir_all(&d).map_err(|e| format!("cannot make {}: {e}", d.display()))?;
        Ok(Scratch(d))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The most a chip's exec may run in the live read. fleet_pulse's curl takes up to 8 s, so 12 s
/// leaves it room and still bounds the list.
fn chip_cap() -> String {
    let c = fleet_base::var("CONTROL_MENU_CHIP_CAP");
    if !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit()) {
        c
    } else {
        "12".to_string() // mechanism: a bound on one chip so the list lands
    }
}

/// A chip's bar text for the list. The exec runs under `timeout -k 1`, which signals its whole
/// process group, and writes to a file, not a pipe, so a child that outlives the kill cannot hold
/// the read open; a chip past the cap reads (timed out).
fn live_text(cmd: &str, raw: &Path, cap: &str) -> String {
    let Ok(file) = std::fs::File::create(raw) else {
        return String::new();
    };
    let st = fleet_base::status(
        Command::new("timeout")
            .args(["-k", "1", cap, "sh", "-c", cmd])
            .stdin(Stdio::null())
            .stdout(file)
            .stderr(Stdio::null()),
    );
    if matches!(st.map(fleet_base::rc_of), Ok(124 | 137)) {
        return "(timed out)".to_string();
    }
    let out = std::fs::read_to_string(raw).unwrap_or_default();
    let text = json::parse(&out)
        .map(|v| json::text_at(&v, "text"))
        .unwrap_or_default();
    if text.is_empty() {
        return text;
    }
    pango::render(&format!("{text}\n"), false).replace('\n', " ")
}

fn hidden(id: &str) -> bool {
    let base = fleet_base::env_set("XDG_STATE_HOME")
        .unwrap_or_else(|| format!("{}/.local/state", fleet_base::var("HOME")));
    std::fs::read_to_string(Path::new(&base).join("waybar/modules.off"))
        .is_ok_and(|t| t.lines().any(|l| l == id))
}

/// Every row: the chips, then one hub row per hub tab, then one window row per described exec bind.
fn rows(live: bool) -> Result<String, String> {
    let m = Menu::load();
    let chips = m.chips();
    let texts = if live {
        live_texts(&m, &chips)?
    } else {
        vec![None; chips.len()]
    };
    let mut out = chip_rows(&m, &chips, texts, live);
    let (_, tabs) = fleet_base::code_and_out(Command::new(hub()).arg("tabs").stderr(Stdio::null()));
    out.push_str(&hub_rows(&tabs));
    let (_, binds) = fleet_base::code_and_out(&mut Command::new(local().join("bin/hypr-binds")));
    out.push_str(&win_rows(&binds));
    Ok(out)
}

/// Each chip's bar text, asked of every chip at once: a slow chip costs its own time, a hung one the cap.
fn live_texts(m: &Menu, chips: &[(String, String, String)]) -> Result<Vec<Option<String>>, String> {
    let tmp = Scratch::new()?;
    let cap = chip_cap();
    Ok(std::thread::scope(|s| {
        let handles: Vec<_> = chips
            .iter()
            .enumerate()
            .map(|(n, c)| {
                let cmd = m.exec(&c.2);
                let raw = tmp.0.join(format!("{n}.raw"));
                let cap = cap.as_str();
                s.spawn(move || (!cmd.is_empty()).then(|| live_text(&cmd, &raw, cap)))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or(None))
            .collect()
    }))
}

fn chip_rows(
    m: &Menu,
    chips: &[(String, String, String)],
    texts: Vec<Option<String>>,
    live: bool,
) -> String {
    let mut out = String::new();
    for ((key, label, id), live_t) in chips.iter().zip(texts) {
        let mut text = if m.field(id, "exec").is_empty() {
            format!("(not in the waybar config: {id})")
        } else if live {
            live_t
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "-".to_string())
        } else {
            String::new()
        };
        if hidden(id) {
            text.push_str(" (hidden on bar)");
        }
        out.push_str(&format!("{key}\t{key:<9} {label:<34} {text}\n"));
    }
    out
}

/// One row per `hub tabs` line: id, label, what it shows.
fn hub_rows(tabs: &str) -> String {
    tabs.lines()
        .map(|l| {
            let f = |i| fleet_base::field(l, i);
            format!("hub\t{:<9} {:<34} {}\t{}\n", "hub", f(1), f(2), f(0))
        })
        .collect()
}

/// One row per described exec bind of `hypr-binds`, less the binds that open this menu.
fn win_rows(binds: &str) -> String {
    let mut out = String::new();
    for l in binds.lines() {
        let f = |i| fleet_base::field(l, i);
        let arg = f(3);
        if f(2) != "exec"
            || f(1).is_empty()
            || arg.ends_with("/control-menu")
            || arg.contains("/control-menu ")
        {
            continue;
        }
        out.push_str(&format!(
            "win\t{:<9} {:<34} {}\t{arg}\n",
            "window",
            f(1),
            f(0)
        ));
    }
    out
}

fn preview(key: &str, arg: &str) -> i32 {
    if key == "win" {
        println!("enter runs this bind through hyprctl dispatch exec_cmd:\n\n{arg}");
        return 0;
    }
    if key == "hub" {
        let cols = fleet_base::var_or("FZF_PREVIEW_COLUMNS", "80");
        let (_, page) = fleet_base::code_and_out(
            Command::new(hub())
                .args(["--once", "--tab", arg])
                .env("COLUMNS", cols),
        );
        fleet_base::out(&page);
        println!("\nenter: hub --popup --tab {arg}");
        return 0;
    }
    let m = Menu::load();
    let Some(id) = m.id_of(key) else {
        println!("no chip '{key}' in {}", m.registry.display());
        return 0;
    };
    let (rc, out, err) = run_chip(&id, &m.exec(&id));
    if rc != 0 || out.is_empty() {
        println!("{id}: exit {rc}, no output");
        fleet_base::out(&err);
    } else {
        println!("{}", pango::ansi(&chip_tip(&out)));
    }
    let (left, right) = (m.field(&id, "on-click"), m.field(&id, "on-click-right"));
    println!(
        "\nenter: {}",
        if left.is_empty() { "nothing" } else { &left }
    );
    if !right.is_empty() {
        println!("alt-enter: {right}");
    }
    0
}

/// A chip's exec run once: exit code, stdout less its last newline, stderr.
fn run_chip(id: &str, cmd: &str) -> (i32, String, String) {
    if cmd.is_empty() {
        return (
            3,
            String::new(),
            format!("no exec for {id} in the waybar config\n"),
        );
    }
    match fleet_base::output(sh(cmd).stdin(Stdio::null())) {
        Ok(o) => (
            fleet_base::rc_of(o.status),
            String::from_utf8_lossy(&o.stdout)
                .trim_end_matches('\n')
                .to_string(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        Err(e) => (127, String::new(), format!("{e}\n")),
    }
}

/// A chip's JSON line's tooltip, else its text.
fn chip_tip(out: &str) -> String {
    let v = json::parse(out).unwrap_or(Value::Null);
    [json::text_at(&v, "tooltip"), json::text_at(&v, "text")]
        .into_iter()
        .find(|t| !t.is_empty())
        .unwrap_or_default()
}

fn click(key: &str, side: &str, arg: &str) -> i32 {
    match key {
        "win" | "hub" if arg.is_empty() => {
            let need = if key == "win" {
                "a window row needs its bind's arg"
            } else {
                "a hub row needs its tab"
            };
            eprintln!("{need}");
            return 1;
        }
        _ => {}
    }
    let m = Menu::load();
    let cmd = m.command_of(key, side, arg);
    if cmd.is_empty() {
        eprintln!("{key} has no {}", click_field(side));
        return 1;
    }
    if let Some(inner) = in_place(&cmd) {
        let _ = fleet_base::status(&mut sh(inner));
        return 0;
    }
    if key == "win" {
        // A Lua long string carries the command verbatim: no quote in it needs escaping.
        let d = format!("hl.dsp.exec_cmd([==[{cmd}]==])");
        let st = fleet_base::status(
            Command::new("hyprctl")
                .args(["dispatch", &d])
                .stdout(Stdio::null()),
        );
        return st.map_or(1, fleet_base::rc_of);
    }
    // HUP is ignored from before the detach until after setsid(): the pane closes as this returns,
    // and a child not yet detached would die with it, losing the click (ui control_menu.bats).
    let detach = r#"trap '' HUP; exec setsid -f env --default-signal=HUP sh -c "$1""#;
    let _ = fleet_base::status(
        Command::new("sh")
            .args(["-c", detach, "sh", &cmd])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    0
}

/// execute (come back to the list) for a click that runs in place, become (close) for one that goes
/// elsewhere. The placeholders stay literal: fzf fills them when it runs the action.
fn action(m: &Menu, key: &str, side: &str, arg: &str) -> String {
    let side = if side.is_empty() { "left" } else { side };
    let verb = if in_place(&m.command_of(key, side, arg)).is_some() {
        "execute"
    } else {
        "become"
    };
    format!("{verb}({} click {{1}} {side} {{3}})", panel::me(TOOL))
}

/// What an event's transform reads from fzf: the prompt, the cursor and the query.
struct Event {
    prompt: String,
    at: String,
}

impl Event {
    fn from_env() -> Event {
        let p = fleet_base::var("FZF_PROMPT");
        Event {
            prompt: if p.is_empty() { IDLE.to_string() } else { p },
            at: format!(
                "{} {}",
                fleet_base::var("FZF_POS"),
                // set-by: fzf, for each bound command
                fleet_base::var("FZF_QUERY")
            ),
        }
    }

    /// The fzf actions for `ev`, and the mark to save when an Enter is held for the load.
    ///
    /// fzf (0.74.1, 0.76.0) drops a read's final result when a search asked for during the read is
    /// queued beside it, and a `wait` on the lost one never ends (ar-9367, ar-11540). So nothing
    /// waits while a read is in flight: an Enter only marks the prompt, and `load` runs it. fzf fires
    /// `load` on the first result after the read ended and handles it and the keys one at a time, so
    /// ctrl-r starts no second read during one. The mark is the cursor and the query: a move or an
    /// edit after the Enter drops it, so a click never runs on another row.
    fn actions(&self, ev: &str, me: &str, mark: &str) -> (String, Option<String>) {
        let st = self.prompt.as_str();
        let opening = OPENING.trim_end_matches("> ");
        // Two toggle-sorts leave the order and start a search: the Enter's own (typed behind a query
        // it would act on the unfiltered first row, dotfiles#4030) and the load's (the list lands
        // even when the read's own result was the one dropped).
        let search = "toggle-sort+toggle-sort";
        let side = match ev {
            "load" if st.starts_with(opening) => {
                let next = st.replacen("opening", "loading", 1);
                return (
                    format!("change-prompt({next})+reload-sync({me} rows --live)"),
                    None,
                );
            }
            "ctrl-r" if st == IDLE => {
                return (
                    format!(
                        "change-prompt({LOADING})+reload-sync({me} rows --live)+refresh-preview"
                    ),
                    None,
                );
            }
            "ctrl-r" => return ("refresh-preview".to_string(), None),
            "enter" if st == IDLE => "left",
            "alt-enter" if st == IDLE => "right",
            "load" if st.ends_with(", then enter> ") => "left",
            "load" if st.ends_with(", then alt-enter> ") => "right",
            "load" => "",
            _ => {
                let base = st.split([',', '>']).next().unwrap_or("");
                return (
                    format!("change-prompt({base}, then {ev}> )"),
                    Some(self.at.clone()),
                );
            }
        };
        let side = if ev == "load" && self.at != mark {
            ""
        } else {
            side
        };
        let mut a = format!("change-prompt({IDLE})+{search}");
        if !side.is_empty() {
            a.push_str(&format!("+wait+transform({me} action {{1}} {side} {{3}})"));
        }
        (a, None)
    }
}

fn menu() -> i32 {
    if fleet_base::which("fzf").is_none() {
        eprintln!("control-menu needs fzf");
        return 2;
    }
    let tmp = match Scratch::new() {
        Ok(t) => t,
        Err(e) => return fleet_base::die(TOOL, &e),
    };
    // The first list is the registry alone, so the menu opens at once; the bar texts replace it on
    // its load, reload-sync, so that list stays on screen until then (a start:reload dropped it).
    let first = match rows(false) {
        Ok(r) => r,
        Err(e) => return fleet_base::die(TOOL, &e),
    };
    let me = panel::me(TOOL);
    let mut c = Command::new("fzf");
    c.args([
        "--ansi",
        "--no-sort",
        "--layout=reverse",
        "--height=100%",
        "--delimiter=\t",
        "--with-nth=2",
    ])
    .arg(format!("--prompt={OPENING}"))
    .arg("--header=enter click (a dropdown opens here, esc comes back)   alt-enter right-click   ctrl-r refresh   ctrl-d/u scroll   esc close")
    .arg(format!("--preview={me} preview {{1}} {{3}}"))
    .arg("--preview-window=right,60%,wrap")
    .arg(format!("--bind={}", panel::SCROLL_BINDS));
    for k in ["load", "ctrl-r", "enter", "alt-enter"] {
        c.arg(format!("--bind={k}:transform({me} on {k})"));
    }
    c.env("CONTROL_MENU_MARK", tmp.0.join("mark"))
        .stdin(Stdio::piped());
    let Ok(mut child) = fleet_base::spawn(&mut c) else {
        return fleet_base::die(TOOL, "cannot start fzf");
    };
    if let Some(mut i) = child.stdin.take() {
        use std::io::Write;
        let _ = i.write_all(first.as_bytes());
    }
    child.wait().map_or(1, fleet_base::rc_of)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_drops_comment_lines_flattens_an_array_and_a_later_file_wins() {
        let d = std::env::temp_dir().join(format!("cmenu-conf-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("config.base"),
            "[\n  // a comment\n  {\"a\": 1, \"u\": \"http://x\"},\n  {\"b\": 2}\n]\n",
        )
        .unwrap();
        std::fs::write(d.join("config.pin-full"), "{\"a\": 3}\n").unwrap();
        let got = config_json(&d).to_json();
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(got, r#"{"a":3,"u":"http://x","b":2}"#);
    }

    fn ev(prompt: &str, at: &str) -> Event {
        Event {
            prompt: prompt.to_string(),
            at: at.to_string(),
        }
    }

    #[test]
    fn an_enter_during_a_read_only_marks_the_prompt_and_no_key_waits_on_a_read() {
        for p in ["control opening", "control loading"] {
            for k in ["enter", "alt-enter"] {
                let (a, m) = ev(&format!("{p}> "), "1 ").actions(k, "M", "");
                assert_eq!(a, format!("change-prompt({p}, then {k}> )"));
                assert_eq!(m.as_deref(), Some("1 "));
            }
            // The last key pressed wins; ctrl-r starts no second read during one.
            let (a, _) = ev(&format!("{p}, then enter> "), "1 ").actions("alt-enter", "M", "");
            assert_eq!(a, format!("change-prompt({p}, then alt-enter> )"));
            assert_eq!(
                ev(&format!("{p}> "), "").actions("ctrl-r", "M", "").0,
                "refresh-preview"
            );
        }
        let load = |p: &str, at: &str| ev(p, at).actions("load", "M", "1 ").0;
        // The first list's load starts the live read and keeps the mark.
        assert_eq!(
            load("control opening, then enter> ", "1 "),
            "change-prompt(control loading, then enter> )+reload-sync(M rows --live)"
        );
        let idle = "change-prompt(control> )+toggle-sort+toggle-sort";
        assert_eq!(load("control loading> ", "1 "), idle);
        assert_eq!(
            load("control loading, then enter> ", "1 "),
            format!("{idle}+wait+transform(M action {{1}} left {{3}})")
        );
        assert_eq!(
            load("control loading, then alt-enter> ", "1 "),
            format!("{idle}+wait+transform(M action {{1}} right {{3}})")
        );
        // A cursor move or an edit after the Enter drops it.
        assert_eq!(load("control loading, then enter> ", "2 "), idle);
        assert_eq!(load("control loading, then enter> ", "1 x"), idle);
        // Negative control: with no read in flight the keys act at once.
        assert_eq!(
            ev(IDLE, "1 ").actions("enter", "M", "").0,
            format!("{idle}+wait+transform(M action {{1}} left {{3}})")
        );
        assert_eq!(
            ev(IDLE, "1 ").actions("ctrl-r", "M", "").0,
            "change-prompt(control loading> )+reload-sync(M rows --live)+refresh-preview"
        );
    }

    #[test]
    fn a_terminal_dropdown_runs_in_place_and_the_gate_prefix_is_dropped() {
        assert_eq!(
            in_place("kitty --class floating-term -e agent-panel"),
            Some("agent-panel")
        );
        // Negative control: a shell click, a URL and a non-terminal bind close the menu.
        assert_eq!(in_place("echo left"), None);
        assert_eq!(in_place("xdg-open https://example.com/x"), None);
        assert_eq!(in_place("kitty -e agent-panel"), None);
        assert_eq!(
            ungated("$HOME/.config/waybar/modules.sh gate custom/ok /x/ok.sh a"),
            "/x/ok.sh a"
        );
        assert_eq!(ungated("/x/bad.sh"), "/x/bad.sh");
    }
}
