//! questions: every question an agent is waiting on you for, answered from one screen (Prefix y).
//! The list, the selected card beside it (ctrl-/ hides it, then moves it under), and the answer
//! right there: a number then enter sends that option, t types an answer, d then enter drops it,
//! p then enter puts a parked one back (parking is agent-web's Park button), g goes to the asking
//! session (reopening it when it has ended), P shows or hides the parked asks (hidden when the
//! panel opens). Data and delivery are kblab ask's, which run agent-ask. An answer is recorded at
//! once and goes out in the background (agent-ask deliver): its row stays, tagged sending, until it
//! went, and a delivery that failed stays tagged failed with why until d then enter clears it.
//!
//! Below the asks, one row per session with a dialog open in its own terminal (a plan to approve,
//! an AskUserQuestion, a permission): its card and options come from `agent-panel dialog`, and a
//! number then enter presses that option through `agent-panel answer`, which refuses when the
//! dialog changed since the card was drawn. A dialog the parser does not know shows the bottom of
//! its pane and is answered in the session (g).

mod rows;

use crate::panel::{self, footer, shell_word, tilde};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const PANEL: &str = "questions";
const KEYS: &str = "1-9 pick . enter send . t type . g go . d drop . p unpark . P parked . C-d/C-u pgup/pgdn scroll card . C-/ layout . esc close";
const USAGE: &str = "\
questions - every question an agent is waiting on you for, answered from one screen (Prefix y)

Usage: questions [verb]

Verbs:
  rows              pending questions, NUL-ended \"<id><TAB><row>\": this tmux session's first,
                    then the live asks oldest first, then the sessions with a dialog open
                    (id @<target>), then the dead asks oldest first, then the answers still
                    sending or failed, then the parked asks soonest back first; in the panel
                    the parked ones only after P
  saved             the rows as the panel last built them (after an answer, P), not built again
  count             one number: Home's Needs you count (hub-figure), what the human has to do
                    fleet-wide; \"?\" when it cannot be read
  key <k> <id> [q]  what a key does, as fzf actions (the picker's one transform handler)
  card <id>         the card for one row (kblab ask show, or agent-panel dialog)
  layout            ctrl-/: the next preview layout (stacked, side, hidden) as an fzf action, saved
  --help, -h        this text
  (no verb)         open the panel

Env: QUESTIONS_KBLAB (kblab), QUESTIONS_NEEDS (hub-figure), FLEET_STATE_FILE (the fleet state
document), QUESTIONS_STATE and QUESTIONS_PARKED (the panel's state files, which the picker makes).";

pub fn cli(args: &[String]) -> i32 {
    panel::ensure_local_bin();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = match a.as_slice() {
        ["rows", ..] => {
            let st = State::from_env();
            st.rows_build();
            print_raw(&st.parked_filter(&st.rows_saved()));
            return 0;
        }
        ["saved", ..] => {
            let st = State::from_env();
            print_raw(&st.parked_filter(&st.rows_saved()));
            return 0;
        }
        ["count", ..] => {
            println!("{}", needs());
            return 0;
        }
        ["key", rest @ ..] => {
            let get = |i: usize| rest.get(i).copied().unwrap_or("");
            State::from_env().key(get(0), get(1), get(2))
        }
        ["card", rest @ ..] => return card(rest),
        ["layout", ..] => {
            println!("{}", panel::layout_next(PANEL));
            return 0;
        }
        [] => return pick(),
        ["-h" | "--help", ..] => {
            println!("{USAGE}");
            return 0;
        }
        [v, ..] => Err(format!("unknown verb: {v} (try --help)")),
    };
    match out {
        Ok(s) => {
            print_raw(&s);
            0
        }
        Err(e) => {
            panel::warn(PANEL, &e);
            1
        }
    }
}

fn print_raw(s: &str) {
    use std::io::Write;
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(s.as_bytes());
    let _ = o.flush();
}

/// kblab, the asks' front: `$QUESTIONS_KBLAB`, else the deployed one.
fn kblab() -> Command {
    let home = crate::var("HOME");
    Command::new(crate::var_or(
        "QUESTIONS_KBLAB",
        &format!("{home}/.local/bin/kblab"),
    ))
}

/// fleet-sessions' state document: a worker host's sessions, which no local read can see.
fn state_file() -> PathBuf {
    if let Some(f) = crate::env_set("FLEET_STATE_FILE") {
        return f.into();
    }
    let base = crate::env_set("XDG_STATE_HOME")
        .unwrap_or_else(|| format!("{}/.local/state", crate::var("HOME")));
    PathBuf::from(base).join("fleet/state.json")
}

/// This binary, as a shell word for an fzf action.
fn me() -> String {
    let p = crate::front::own_exe().map_or_else(|_| PANEL.to_string(), |p| p.display().to_string());
    shell_word(&p)
}

/// Home's Needs you count, from hub-figure's cache so a bar that ticks every 3 s starts no hub per tick.
fn needs() -> String {
    let mut cmd = Command::new(crate::var_or("QUESTIONS_NEEDS", "hub-figure"));
    cmd.arg("needs_headline").stderr(Stdio::null());
    let (_, out) = crate::code_and_out(&mut cmd);
    let n = out.trim_end_matches('\n');
    if n.is_empty() {
        "?".into()
    } else {
        n.into()
    }
}

/// The project a session or panel target is named for: "<world>/", ":<window>" and "-agent-N" off.
fn session_project(s: &str) -> &str {
    let s = s.split_once('/').map_or(s, |(_, r)| r);
    let digits = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    let s = match s.rsplit_once(':') {
        Some((h, n)) if !h.is_empty() && digits(n) => h,
        _ => s,
    };
    match s.rsplit_once("-agent-") {
        Some((h, n)) if !h.is_empty() && digits(n) => h,
        _ => s,
    }
}

/// The short project name a row has room for: the registry's slug, else the free rule.
fn project_slug(name: &str) -> String {
    project_map::cached().map_or_else(|| project_map::slug_of(name), |r| r.slug(name))
}

/// A row's name: the project's slug, or the session's project's when the asker gave none.
fn slug(project: &str, session: &str) -> String {
    project_slug(if project.is_empty() {
        session_project(session)
    } else {
        project
    })
}

/// Who asked, as the rows name it: the slug and the session's agent number.
fn who_of(project: &str, session: &str) -> String {
    let s = slug(project, session);
    match rows::agent_number(session) {
        Some(n) => format!("{s}:{n}"),
        None => s,
    }
}

/// One ask as `kblab ask file` reads it.
#[derive(Default)]
struct Ask {
    status: String,
    delivery: String,
    note: String,
    parked: bool,
    opts: Vec<String>,
    question: String,
    who: String,
}

fn ask_load(id: &str) -> Ask {
    let mut cmd = kblab();
    cmd.args(["ask", "file", id]).stderr(Stdio::null());
    let (_, text) = crate::code_and_out(&mut cmd);
    let mut a = Ask::default();
    let (mut project, mut session) = (String::new(), String::new());
    let now = crate::clock::utc_z(crate::clock::now());
    for line in text.lines() {
        let (k, v) = line.split_once(": ").unwrap_or((line, line));
        match k {
            "status" => a.status = v.into(),
            "delivery" => a.delivery = v.into(),
            "delivery_note" => a.note = v.into(),
            "parked_until" => a.parked = v > now.as_str(),
            "options" => {
                a.opts = v.split('|').map(str::to_string).collect();
                if a.opts.last().is_some_and(String::is_empty) {
                    a.opts.pop();
                }
            }
            "question" => a.question = v.into(),
            "project" => project = v.into(),
            "session" => session = v.into(),
            _ => {}
        }
    }
    a.who = who_of(&project, &session);
    a
}

/// `kblab ask <args>`, with its rc and error text (stdout too when `both`).
fn ask(args: &[&str], both: bool) -> (i32, String) {
    let mut cmd = kblab();
    cmd.arg("ask").args(args);
    run_err(cmd, both)
}

/// A call's exit code and its trimmed stderr (stdout dropped), or both streams when `both`.
fn run_err(mut cmd: Command, both: bool) -> (i32, String) {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match crate::output(&mut cmd) {
        Ok(o) => {
            let mut t = String::new();
            if both {
                t.push_str(&String::from_utf8_lossy(&o.stdout));
            }
            t.push_str(&String::from_utf8_lossy(&o.stderr));
            (crate::rc_of(o.status), t.trim_end_matches('\n').to_string())
        }
        Err(e) => (127, e.to_string()),
    }
}

/// POSIX cksum's CRC of `s`: a dialog target's snapshot name, a plain number.
fn cksum(s: &str) -> u32 {
    fn feed(mut crc: u32, b: u8) -> u32 {
        crc ^= u32::from(b) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04C1_1DB7
            } else {
                crc << 1
            };
        }
        crc
    }
    let mut crc = s.bytes().fold(0, feed);
    let mut n = s.len();
    while n > 0 {
        crc = feed(crc, (n & 0xff) as u8);
        n >>= 8;
    }
    !crc
}

/// The panel's state: the armed choice between a key and its enter, the rows as last built and
/// the parked toggle, each a file the picker makes. Outside the panel none is set.
struct State {
    file: Option<PathBuf>,
    parked: Option<PathBuf>,
    bg: bool,
    answered: String,
    me: String,
    c: panel::Palette,
}

impl State {
    fn from_env() -> State {
        State {
            file: crate::env_set("QUESTIONS_STATE").map(PathBuf::from),
            parked: crate::env_set("QUESTIONS_PARKED").map(PathBuf::from),
            bg: crate::env_set("QUESTIONS_BG").is_some(),
            answered: crate::var("QUESTIONS_ANSWERED"),
            me: me(),
            c: panel::palette(),
        }
    }

    fn side(&self, ext: &str) -> Option<PathBuf> {
        self.file
            .as_ref()
            .map(|f| PathBuf::from(format!("{}.{ext}", f.display())))
    }

    /// "<mode> <opt> <id> <seen...>" as `read -r mode opt sid seen` splits it.
    fn read(&self) -> [String; 4] {
        let text = self
            .file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .unwrap_or_default();
        split4(text.lines().next().unwrap_or(""))
    }

    fn write(&self, words: &[&str]) {
        if let Some(f) = &self.file {
            let _ = std::fs::write(f, format!("{}\n", words.join(" ")));
        }
    }

    fn parked_shown(&self) -> bool {
        match &self.parked {
            None => true,
            Some(p) => {
                std::fs::read_to_string(p)
                    .unwrap_or_default()
                    .trim_end_matches('\n')
                    == "show"
            }
        }
    }

    fn parked_filter(&self, rows: &str) -> String {
        if self.parked_shown() {
            rows.to_string()
        } else {
            rows::unparked(rows)
        }
    }

    /// The rows built now into the state's `.rows`, whole or not at all.
    fn rows_build(&self) {
        let Some(dst) = self.side("rows") else { return };
        let tmp = self
            .side(&format!("rows.{}", std::process::id()))
            .unwrap_or_else(|| dst.clone());
        if std::fs::write(&tmp, rows::build(&self.answered, &self.c)).is_ok() {
            let _ = std::fs::rename(&tmp, &dst);
        }
    }

    /// The rows as last built, built first when there are none; outside the panel built each time.
    fn rows_saved(&self) -> String {
        let Some(saved) = self.side("rows") else {
            return rows::build(&self.answered, &self.c);
        };
        if !saved.exists() {
            self.rows_build();
        }
        std::fs::read_to_string(saved).unwrap_or_default()
    }

    fn waiting(&self, rows: &str) -> String {
        let hint = match self.parked {
            None => "",
            Some(_) if self.parked_shown() => " (P hides)",
            Some(_) => " (P shows)",
        };
        rows::waiting(&rows::count(rows), hint)
    }

    fn header_count(&self) -> String {
        format!("change-header~{}~+", self.waiting(&self.rows_saved()))
    }

    /// Say what happened and reload the rows; with an id, a background wait for that answer's
    /// delivery. From a key the cursor goes back where it was once the rows load (FZF_POS into
    /// .jump); from a background send a choice armed meanwhile keeps its footer. The reload goes
    /// last: under --track fzf drops every action after a reload in the same chain.
    fn after(&self, msg: &str, id: &str, answered: &str) -> String {
        let mut out = String::new();
        let mut mode = String::new();
        if !self.bg {
            if let (Some(jump), Some(pos)) = (self.side("jump"), crate::env_set("FZF_POS")) {
                let _ = std::fs::write(jump, format!("{pos}\n"));
            }
            out.push_str("hide-input+change-prompt~~+");
        } else {
            mode = self.read()[0].clone();
        }
        if mode.is_empty() || mode == "said" {
            self.write(&["said"]);
            out.push_str(&footer(msg));
            out.push('+');
        }
        if !id.is_empty() {
            out.push_str(&format!(
                "bg-transform({} key delivered {})+",
                self.me,
                shell_word(id)
            ));
        }
        let answered = if answered.is_empty() {
            self.answered.as_str()
        } else {
            answered
        };
        let env = if answered.is_empty() {
            String::new()
        } else {
            format!("QUESTIONS_ANSWERED={} ", shell_word(answered))
        };
        out.push_str(&format!("reload({env}{} rows)", self.me));
        out
    }

    fn key(&self, k: &str, id: &str, q: &str) -> Result<String, String> {
        let [mode, opt, sid, seen] = self.read();
        let typing = mode == "typing";
        Ok(match k {
            // Moving to another question disarms a choice made on the last one; typing keeps going.
            "focus" => self.focus(&mode, &sid, id),
            "fit" if mode.is_empty() => footer(KEYS),
            "fit" => String::new(),
            "esc" => self.esc(&mode),
            "g" | "P" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "d" | "p" | "t"
                if typing =>
            {
                format!("put({k})")
            }
            "g" => self.go(id),
            "P" => self.toggle_parked(),
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "d" | "p" | "t" => {
                self.answer_key(k, id)
            }
            "submit" => {
                if sid.starts_with('@') && (mode == "armed" || (typing && !q.is_empty())) {
                    return Ok(self.submit_dialog(&mode, &opt, &sid, &seen));
                }
                self.enter(&mode, &opt, &sid, &seen, q)
            }
            "enter" => self.enter(&mode, &opt, &sid, &seen, q),
            "dsend" => self.dsend(id, q),
            "delivered" => self.delivered(id),
            "loaded" => self.loaded(typing),
            _ => return Err(format!("unknown key: {k}")),
        })
    }

    /// Moving to another question disarms a choice made on the last one; typing keeps going.
    fn focus(&self, mode: &str, sid: &str, id: &str) -> String {
        match mode {
            "" => footer(KEYS),
            "said" | "typing" => String::new(),
            _ if sid == id => String::new(),
            _ => {
                self.write(&[""]);
                footer(KEYS)
            }
        }
    }

    /// esc: out of a choice or the input back to the list; from the list, close the panel.
    fn esc(&self, mode: &str) -> String {
        if mode.is_empty() || mode == "said" {
            return "abort".into();
        }
        self.write(&[""]);
        let mut o = "hide-input+change-prompt~~+".to_string();
        if mode == "typing" {
            o.push_str(&self.header_count());
        }
        o + &footer(KEYS)
    }

    /// The rows loaded: the cursor back where a key left it (.jump), and the header's count.
    fn loaded(&self, typing: bool) -> String {
        let mut j = String::new();
        if let Some(jump) = self.side("jump") {
            let p = std::fs::read_to_string(&jump).unwrap_or_default();
            let _ = std::fs::remove_file(&jump);
            let p = p.lines().next().unwrap_or("");
            if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
                j = format!("pos({p})");
            }
        }
        let h = if typing {
            String::new()
        } else {
            self.header_count().trim_end_matches('+').to_string()
        };
        let sep = if !j.is_empty() && !h.is_empty() {
            "+"
        } else {
            ""
        };
        format!("{j}{sep}{h}")
    }

    fn go(&self, id: &str) -> String {
        if id.is_empty() {
            return String::new();
        }
        // A prompt row names its session already; agent-panel owns the hop.
        if let Some(t) = id.strip_prefix('@') {
            return format!("execute-silent(agent-panel jump {})+abort", shell_word(t));
        }
        // agent-ask resolves the session and reopens an ended one through fleet-dispatch.
        match ask(&["target", "--reopen", id], true) {
            (0, to) => format!("execute-silent(agent-panel jump {})+abort", shell_word(&to)),
            (_, to) => footer(if to.is_empty() {
                "no session to go to"
            } else {
                &to
            }),
        }
    }

    fn toggle_parked(&self) -> String {
        let Some(p) = &self.parked else {
            return String::new();
        };
        // A choice armed on a row P is about to hide must not ride a later enter.
        self.write(&["said"]);
        let _ = std::fs::write(p, if self.parked_shown() { "" } else { "show\n" });
        // P is also the refresh: asks that came or went since the last build show now.
        self.rows_build();
        let msg = if self.parked_shown() {
            "parked asks shown . P hides them"
        } else {
            "parked asks hidden . P shows them"
        };
        format!(
            "{}{}+reload({} saved)",
            self.header_count(),
            footer(msg),
            self.me
        )
    }

    fn answer_key(&self, k: &str, id: &str) -> String {
        if id.is_empty() {
            return String::new();
        }
        if let Some(t) = id.strip_prefix('@') {
            return self.dialog_key(k, t);
        }
        let a = ask_load(id);
        if let Some(msg) = self.not_pending(&a, k, id) {
            return msg;
        }
        match k {
            "t" => {
                self.write(&["typing", "-", id]);
                format!(
                    "show-input+clear-query+change-prompt~answer> ~+change-header~{}~+{}",
                    tilde(&head4(&panel::fit(&format!(
                        "answering {}: {}",
                        a.who, a.question
                    )))),
                    footer("enter sends . esc cancels")
                )
            }
            "d" => {
                self.write(&["drop", "-", id]);
                footer(&format!(
                    "drop {id} (nobody gets an answer)? enter drops . esc cancels"
                ))
            }
            "p" if a.parked => {
                self.write(&["unpark", "-", id]);
                footer(&format!(
                    "put {id} back on the list now? enter unparks . esc cancels"
                ))
            }
            "p" => footer(&format!(
                "{id} is not parked . park it with the Park button on agent-web's Waiting page"
            )),
            n => {
                let i: usize = n.parse().unwrap_or(0);
                match a.opts.get(i.wrapping_sub(1)) {
                    Some(o) => {
                        self.write(&["armed", n, id]);
                        footer(&format!(
                            "send {n} \"{o}\" to {}? enter sends . esc cancels",
                            a.who
                        ))
                    }
                    None => footer(&format!("no option {n} here . t types an answer")),
                }
            }
        }
    }

    /// The footer for a key on an ask no longer pending, or None when it is pending.
    fn not_pending(&self, a: &Ask, k: &str, id: &str) -> Option<String> {
        // An answer on its way, or one that failed: g goes there, d then enter clears a failed one.
        if a.status == "answered" && a.delivery == "failed" {
            if k == "d" {
                self.write(&["seen", "-", id]);
                return Some(footer(&format!(
                    "clear the not-delivered note on {id}? enter clears . esc cancels"
                )));
            }
            let note = if a.note.is_empty() {
                "agent-ask deliver failed"
            } else {
                &a.note
            };
            return Some(footer(&format!(
                "answered, not delivered: {note} . g goes there . d clears it"
            )));
        }
        if a.status == "answered" && (a.delivery == "queued" || a.delivery == "delivering") {
            return Some(footer(&format!(
                "answered . sending it to {} . g goes there",
                a.who
            )));
        }
        // A key pressed before the reload after a send lands on a row closed meanwhile: refresh.
        if a.status != "pending" {
            let st = if a.status.is_empty() {
                "closed"
            } else {
                &a.status
            };
            return Some(self.after(
                &format!("that question was just {st}; the list is refreshed"),
                "",
                "",
            ));
        }
        None
    }

    /// A number arms that dialog option (one that takes text opens the answer line), t opens the
    /// line for the option that takes text. The option's text goes in the state, so the answer
    /// can refuse when the pane no longer shows it.
    fn dialog_key(&self, k: &str, t: &str) -> String {
        match k {
            "d" => return footer("a dialog is answered, not dropped . g goes there"),
            "p" => return footer("a dialog is answered, not parked . g goes there"),
            _ => {}
        }
        let mut cmd = Command::new("agent-panel");
        cmd.args(["dialog", t, "--options"]).stderr(Stdio::null());
        let (_, text) = crate::code_and_out(&mut cmd);
        let opts: Vec<[&str; 3]> = text
            .lines()
            .map(|l| {
                let mut f = l.splitn(3, '\t');
                [
                    f.next().unwrap_or(""),
                    f.next().unwrap_or(""),
                    f.next().unwrap_or(""),
                ]
            })
            .collect();
        if opts.is_empty() {
            return footer("no dialog to answer here . g goes there");
        }
        let at = opts
            .iter()
            .find(|o| if k == "t" { o[1] == "1" } else { o[0] == k });
        let Some([key, free, text]) = at else {
            return footer(&if k == "t" {
                "this one takes no typed answer . pick a number".to_string()
            } else {
                format!("no option {k} here . pick one the card shows")
            });
        };
        let target = format!("@{t}");
        if *free == "1" {
            self.write(&["typing", key, &target, text]);
            format!(
                "show-input+clear-query+change-prompt~answer> ~+change-header~{}~+{}",
                tilde(&head4(&panel::fit(&format!("answering {t}: {text}")))),
                footer("enter sends . esc cancels")
            )
        } else {
            self.write(&["armed", key, &target, text]);
            footer(&format!(
                "send {key} \"{text}\" to {t}? enter sends . esc cancels"
            ))
        }
    }

    /// Press the option in the pane; whatever came of it the list reloads, the card may be stale.
    fn dialog_send(&self, k: &str, target: &str, seen: &str, typed: &str) -> String {
        let t = target.strip_prefix('@').unwrap_or(target);
        let mut cmd = Command::new("agent-panel");
        cmd.args(["answer", t, k, "--expect", seen, "--"]);
        if !typed.is_empty() {
            cmd.arg(typed);
        }
        let (rc, err) = run_err(cmd, false);
        let or = |d: &str| {
            if err.is_empty() {
                d.to_string()
            } else {
                err.clone()
            }
        };
        match rc {
            0 => self.after(&format!("sent {k} \"{seen}\" to {t}"), "", t),
            3 => self.after(
                &format!("not taken: {t} did not move on . g goes there"),
                "",
                "",
            ),
            4 => self.after(
                &format!("not sent: {}", or("the dialog changed or closed")),
                "",
                "",
            ),
            _ => self.after(
                &format!("not sent: {}", or("agent-panel answer failed")),
                "",
                "",
            ),
        }
    }

    /// A dialog's press from enter: in the background (key dsend) from a snapshot of the choice,
    /// which also guards that row while it sends.
    fn submit_dialog(&self, mode: &str, opt: &str, sid: &str, seen: &str) -> String {
        let n = cksum(sid);
        let t = sid.trim_start_matches('@');
        let Some(snap) = self.side(&format!("send.{n}")) else {
            return String::new();
        };
        if snap.exists() {
            return footer(&format!("still sending to {t} . wait for it"));
        }
        let _ = std::fs::write(&snap, format!("{mode} {opt} {sid} {seen}\n"));
        self.write(&[""]);
        format!(
            "bg-transform({} key dsend {n} {{q}})+hide-input+change-prompt~~+{}{}",
            self.me,
            self.header_count(),
            footer(&format!("sending {opt} \"{seen}\" to {t} ..."))
        )
    }

    /// The press of submit's snapshot `id`; the snapshot goes however the press ends.
    fn dsend(&self, id: &str, q: &str) -> String {
        let Some(snap) = self.side(&format!("send.{id}")) else {
            return String::new();
        };
        let Ok(text) = std::fs::read_to_string(&snap) else {
            return String::new();
        };
        crate::signals::catch(&[
            crate::signals::SIGTERM,
            crate::signals::SIGHUP,
            crate::signals::SIGINT,
        ]);
        let [mode, opt, sid, seen] = split4(text.lines().next().unwrap_or(""));
        let bg = State {
            bg: true,
            ..State::from_env()
        };
        let typed = if mode == "typing" { q } else { "" };
        let out = bg.dialog_send(&opt, &sid, &seen, typed);
        let _ = std::fs::remove_file(&snap);
        if crate::signals::caught().is_some() {
            std::process::exit(143);
        }
        out
    }

    /// After an answer, in the background: once agent-ask deliver sent it (or failed), the rows
    /// again, and what came of it when nothing else is armed.
    fn delivered(&self, id: &str) -> String {
        let mut cmd = kblab();
        cmd.args(["ask", "wait", id]).stderr(Stdio::null());
        let (_, d) = crate::code_and_out(&mut cmd);
        let a = ask_load(id);
        let bg = State {
            bg: true,
            ..State::from_env()
        };
        let note = |dflt: &str| {
            if a.note.is_empty() {
                dflt.to_string()
            } else {
                a.note.clone()
            }
        };
        let msg = match d.trim_end_matches('\n') {
            "done" => format!("delivered to {}: {}", a.who, note("sent")),
            "failed" => format!(
                "not delivered to {}: {} . g goes there",
                a.who,
                note("agent-ask deliver failed")
            ),
            "queued" | "delivering" => format!(
                "still sending to {} . is agent-ask-deliver.path running?",
                a.who
            ),
            _ => KEYS.to_string(),
        };
        bg.after(&msg, "", "")
    }

    /// The footer for a kblab ask verb that failed; `clear` drops the armed state.
    fn failed(&self, what: &str, verb: &str, err: &str, clear: bool) -> String {
        if clear {
            self.write(&[""]);
        }
        let why = if err.is_empty() {
            format!("kblab ask {verb} failed")
        } else {
            err.to_string()
        };
        footer(&format!("{what}: {why}"))
    }

    /// Send the armed choice.
    fn enter(&self, mode: &str, opt: &str, sid: &str, seen: &str, q: &str) -> String {
        let failed =
            |what: &str, verb: &str, err: &str, clear: bool| self.failed(what, verb, err, clear);
        match mode {
            "armed" => {
                if sid.starts_with('@') {
                    return self.dialog_send(opt, sid, seen, "");
                }
                let a = ask_load(sid);
                let i: usize = opt.parse().unwrap_or(0);
                let o = a.opts.get(i.wrapping_sub(1)).cloned().unwrap_or_default();
                match ask(&["answer", sid, &format!("answer={o}")], false) {
                    (0, _) => self.after(
                        &format!("answered \"{o}\" . sending it to {}", a.who),
                        sid,
                        "",
                    ),
                    (_, e) => failed("not sent", "answer", &e, true),
                }
            }
            "typing" => {
                if q.is_empty() {
                    return footer("type an answer first . esc cancels");
                }
                if sid.starts_with('@') {
                    return self.dialog_send(opt, sid, seen, q);
                }
                match ask(&["answer", sid, &format!("answer={q}")], false) {
                    (0, _) => self.after("answered . sending it", sid, ""),
                    (_, e) => failed("not sent", "answer", &e, false),
                }
            }
            "seen" => match ask(&["seen", sid], false) {
                (0, _) => self.after(&format!("cleared {sid}"), "", ""),
                (_, e) => failed("not cleared", "seen", &e, true),
            },
            "drop" => match ask(&["drop", sid, "dropped", "by", "the", "human"], false) {
                (0, _) => self.after(&format!("dropped {sid}"), "", ""),
                (_, e) => failed("not dropped", "drop", &e, true),
            },
            "unpark" => match ask(&["release", sid], true) {
                (0, out) => self.after(
                    &if out.is_empty() {
                        format!("unparked {sid}")
                    } else {
                        out
                    },
                    "",
                    "",
                ),
                (_, e) => failed("not unparked", "release", &e, true),
            },
            _ => footer(&format!("press a number, t, d or p first . {KEYS}")),
        }
    }
}

/// `read -r a b c rest`: three words, then the rest of the line, trimmed.
fn split4(line: &str) -> [String; 4] {
    let mut rest = line.trim();
    let mut out: [String; 4] = Default::default();
    for slot in out.iter_mut().take(3) {
        let (w, r) = rest.split_once([' ', '\t']).unwrap_or((rest, ""));
        *slot = w.to_string();
        rest = r.trim_start();
    }
    out[3] = rest.to_string();
    out
}

fn head4(s: &str) -> String {
    s.lines().take(4).collect::<Vec<_>>().join("\n")
}

/// The card for one row: a dialog's from agent-panel (a dialog it cannot read: the bottom of its
/// pane), an ask's from kblab ask show.
fn card(args: &[&str]) -> i32 {
    match args.first().and_then(|a| a.strip_prefix('@')) {
        Some(t) => {
            let mut cmd = Command::new("agent-panel");
            cmd.args(["dialog", t]).stderr(Stdio::null());
            if crate::status(&mut cmd).is_ok_and(|s| s.success()) {
                return 0;
            }
            print_raw(&prompt_card(t));
            0
        }
        None => {
            let mut cmd = kblab();
            cmd.arg("ask").arg("show").args(args);
            crate::status(&mut cmd).map_or(127, crate::rc_of)
        }
    }
}

/// The card for a dialog agent-panel cannot read (a permission prompt): the session from the
/// state document and the bottom of its pane, where the dialog is drawn.
fn prompt_card(t: &str) -> String {
    let mut out = session_lines(t);
    out.push('\n');
    out.push_str(&pane_tail(t));
    out
}

/// The hub state's lines for the session at target `t`: reason, topic, doing, said.
fn session_lines(t: &str) -> String {
    let c = panel::palette();
    let mut out = String::new();
    let doc = std::fs::read_to_string(state_file())
        .ok()
        .and_then(|d| crate::json::parse(&d));
    if let Some(d) = doc {
        let show = |v: &crate::json::Value| match v {
            crate::json::Value::Null => "null".to_string(),
            v => v.text(),
        };
        let or_dash = |v: &crate::json::Value| {
            if matches!(v, crate::json::Value::Null) {
                "-".into()
            } else {
                v.text()
            }
        };
        for s in d
            .at("sessions")
            .items()
            .iter()
            .filter(|s| s.str_at("target") == t)
        {
            out.push_str(&format!(
                "{}{}  {}{}\n",
                c.inp,
                s.str_at("target"),
                show(s.at("reason")),
                c.off
            ));
            out.push_str(&format!(
                "{}topic{}  {}\n",
                c.dim,
                c.off,
                or_dash(s.at("topic"))
            ));
            out.push_str(&format!(
                "{}doing{}  {}\n",
                c.dim,
                c.off,
                or_dash(s.at("doing"))
            ));
            out.push_str(&format!(
                "{}said{}   {}\n",
                c.dim,
                c.off,
                or_dash(s.at("said"))
            ));
        }
    }
    out
}

/// The last 30 lines of the pane at `t` up to its last non-blank one.
fn pane_tail(t: &str) -> String {
    let mut out = String::new();
    let (world, local) = t.split_once('/').unwrap_or((t, t));
    let mut cmd = Command::new("tmux");
    cmd.args(["-L", world, "capture-pane", "-p", "-J", "-t", local])
        .stderr(Stdio::null());
    let (_, pane) = crate::code_and_out(&mut cmd);
    let lines: Vec<&str> = pane.lines().map(str::trim_end).collect();
    if let Some(last) = lines.iter().rposition(|l| !l.is_empty()) {
        let from = last.saturating_sub(29);
        for l in &lines[from..=last] {
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

/// Open the panel.
fn pick() -> i32 {
    let fail = |e: String| {
        panel::warn(PANEL, &e);
        1
    };
    if crate::which("fzf").is_none() {
        return fail("fzf is not on PATH".into());
    }
    let cycle = format!("{} layout", me());
    let layout = match panel::layout_args(PANEL, "side", &cycle) {
        Ok(l) => l,
        Err(e) => return fail(e),
    };
    let dir = std::env::temp_dir();
    let tag = format!("questions.{}", std::process::id());
    let (state, parked) = (
        dir.join(format!("{tag}.state")),
        dir.join(format!("{tag}.parked")),
    );
    for f in [&state, &parked] {
        if let Err(e) = std::fs::write(f, "") {
            return fail(format!("{}: {e}", f.display()));
        }
    }
    std::env::set_var("QUESTIONS_STATE", &state);
    std::env::set_var("QUESTIONS_PARKED", &parked);
    let st = State::from_env();
    st.rows_build();
    let saved = st.rows_saved();
    let args = fzf_args(&st, &saved, layout);
    let mut cmd = Command::new("fzf");
    cmd.args(&args).stdin(Stdio::piped()).stdout(Stdio::null());
    let rc = match crate::spawn(&mut cmd) {
        Ok(mut child) => {
            if let Some(mut w) = child.stdin.take() {
                let _ = std::io::Write::write_all(&mut w, st.parked_filter(&saved).as_bytes());
            }
            let _ = child.wait();
            0
        }
        Err(e) => fail(format!("fzf: {e}")),
    };
    clean_state(&dir, &tag, &parked);
    rc
}

/// fzf's arguments for the panel: the base, the layout, the columns and every key binding.
fn fzf_args(st: &State, saved: &str, layout: Vec<String>) -> Vec<String> {
    let me = &st.me;
    let mut args: Vec<String> = panel::FZF_BASE.iter().map(|s| s.to_string()).collect();
    args.extend(layout);
    args.extend(
        [
            "--read0",
            "--no-wrap",
            "--no-input",
            "--disabled",
            "--with-nth=2..",
            "--track",
            "--id-nth=1",
            "--border-label= questions ",
            "--border-label-pos=3",
        ]
        .map(String::from),
    );
    args.push(format!("--header={}", st.waiting(saved)));
    args.push(format!("--footer={KEYS}"));
    args.push(format!(
        "--preview=AGENT_ASK_COLOR=1 COLUMNS=$FZF_PREVIEW_COLUMNS {me} card {{1}}"
    ));
    for k in [
        "1", "2", "3", "4", "5", "6", "7", "8", "9", "d", "p", "P", "t", "g",
    ] {
        args.push(format!("--bind={k}:transform({me} key {k} {{1}} {{q}})"));
    }
    args.push(format!(
        "--bind=enter:transform({me} key submit {{1}} {{q}})"
    ));
    args.push(format!("--bind=esc:transform({me} key esc {{1}})"));
    args.push(format!("--bind=focus:transform({me} key focus {{1}})"));
    args.push(format!("--bind=start,resize:transform({me} key fit)"));
    args.push(format!("--bind=load:transform({me} key loaded)"));
    args
}

/// The state files go with the panel: the state, its .rows/.jump/.send.* and the toggle.
fn clean_state(dir: &std::path::Path, tag: &str, parked: &std::path::Path) {
    let prefix = format!("{tag}.state");
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let _ = std::fs::remove_file(parked);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cksum_matches_posix_cksum() {
        // printf %s '@main/demo:1' | cksum; printf '' | cksum
        assert_eq!(cksum(""), 4_294_967_295);
        assert_eq!(cksum("a"), 1_220_704_766);
    }

    #[test]
    fn split4_reads_like_read_r() {
        assert_eq!(
            split4("armed 2 @t the option text"),
            ["armed", "2", "@t", "the option text"].map(String::from)
        );
        assert_eq!(split4("said"), ["said", "", "", ""].map(String::from));
        assert_eq!(split4(""), ["", "", "", ""].map(String::from));
    }

    #[test]
    fn session_project_strips_world_window_and_agent() {
        assert_eq!(session_project("lab/demo-agent-4:1"), "demo");
        assert_eq!(
            session_project("unity-core-playground-agent-60"),
            "unity-core-playground"
        );
        assert_eq!(session_project("hub"), "hub");
    }
}
