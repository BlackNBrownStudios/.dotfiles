//! `agent-voice`: say something into a Claude session. A gungan take is typed into a live session's
//! pane or starts a new one; Super+Alt+R runs it. The verbs and exits: `usage.txt`; the human's
//! doc: `.config/hypr/docs/voice.md`. The send and its guard: `send.rs`.

pub mod send;

use fleet_base::json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TOOL: &str = "agent-voice";
const RECOVER: &str = "The text is on the clipboard and in gungan history.";
/// How many recent pages are searched for a tmux: ref; older than that, no session is "paged".
const REF_PAGES: &str = "50"; // mechanism: how far back a page still names the likeliest target
/// The width the picker's header folds the take to, at spaces.
const HEADER_COLS: usize = 100; // mechanism: fits the floating picker's window
/// How much of a session's `doing` a picker row shows, in characters.
const DOING_CHARS: usize = 60; // mechanism: keeps a row on one line of the picker

fn die(msg: &str) -> i32 {
    eprintln!("{TOOL}: {msg}");
    1
}

pub fn run(argv: &[String]) -> i32 {
    let rest = argv.get(1..).unwrap_or_default();
    match argv.first().map_or("", String::as_str) {
        "" => take(),
        "pick" => pick(rest.first().map_or("", String::as_str)),
        "targets" => {
            for l in targets() {
                println!("{l}");
            }
            0
        }
        "send" => send_cli(rest),
        "-h" | "--help" | "help" => {
            print!("{}", include_str!("usage.txt"));
            0
        }
        cmd => die(&format!("unknown command '{cmd}' (see --help)")),
    }
}

/// The picker's window is gone by the time a send ends, so the outcome is a popup, with gungan's
/// replace tag (the synchronous hint, which dunst and swaync both honour), so it replaces gungan's
/// own "transcribed" card instead of piling up.
fn toast(title: &str, body: &str) {
    let mut c = Command::new("notify-send");
    c.args([
        "-t",
        "5000",
        "-h",
        "string:x-canonical-private-synchronous:gungan",
        title,
        body,
    ]);
    let _ = fleet_base::output(&mut c);
}

/// Where takes wait for the picker.
fn takes_dir() -> PathBuf {
    let run = fleet_base::env_set("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
    Path::new(&run).join("agent-voice")
}

/// The hotkey: the first press starts a take and returns; the second ends it, and its text opens
/// the picker in a floating terminal.
fn take() -> i32 {
    let dir = takes_dir();
    let log = dir.join("gungan.log");
    // stderr to a file: on the starting press the recorder keeps it open for the whole take.
    let Ok(err) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::File::create(&log)) else {
        return die(&format!("cannot write {}", log.display()));
    };
    let mut g = Command::new("gungan");
    g.args(["--print", "record"])
        .stdin(Stdio::null())
        .stderr(err);
    let text = match fleet_base::output(&mut g) {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .trim_end_matches('\n')
            .to_string(),
        _ => {
            let why = std::fs::read_to_string(&log).unwrap_or_default();
            toast(
                "Voice: gungan failed",
                why.trim_end_matches('\n').lines().last().unwrap_or(""),
            );
            return 1;
        }
    };
    if text.is_empty() {
        return 0; // the take just started, or nothing was heard
    }
    match (new_take(&dir, &text), fleet_base::checkout::own_exe()) {
        (Ok(f), Ok(me)) => {
            use std::os::unix::process::CommandExt;
            let e = Command::new("kitty")
                .args(["--class", "floating-term", "-e"])
                .arg(me)
                .arg("pick")
                .arg(f)
                .exec();
            die(&format!("cannot start kitty: {e}"))
        }
        (Err(e), _) | (_, Err(e)) => die(&format!("cannot hand the take to the picker: {e}")),
    }
}

/// A new owner-only file in `dir` holding the take's text and a newline.
fn new_take(dir: &Path, text: &str) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut n = 0u64;
    loop {
        let p = dir.join(format!("take.{}.{n}", std::process::id()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&p)
        {
            Ok(mut f) => return f.write_all(format!("{text}\n").as_bytes()).map(|_| p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// The ref of the newest of the last pages that names a tmux session, "" for none.
fn paged_ref() -> String {
    let (rc, out) =
        fleet_base::code_and_out(Command::new("agent-notify").args(["list", "-n", REF_PAGES]));
    if rc != 0 {
        return String::new();
    }
    out.lines()
        .filter_map(|l| fleet_base::field(l, 4).strip_prefix("tmux:"))
        .next_back()
        .unwrap_or("")
        .to_string()
}

/// The picker's rows, `<target><TAB><label>`: the paged session first, then idle ones by newest,
/// then busy and shell (at its prompt, on its own background job), then a new session per project
/// with a checkout. A session in a dialog is left out: a line typed there would answer the dialog.
fn targets() -> Vec<String> {
    let paged = paged_ref();
    let rank = |r: &Value| match r.at("target").as_str() {
        Some(t) if t == paged => 0,
        _ if r.str_at("status") == "idle" => 1,
        _ => 2,
    };
    let mut rows: Vec<Value> = send::panel_rows()
        .into_iter()
        .filter(|r| r.str_at("status") != "waiting")
        .collect();
    let since = |r: &Value| r.or("idle_since", &Value::Null).as_f64().unwrap_or(0.0);
    rows.sort_by(|a, b| rank(a).cmp(&rank(b)).then(since(b).total_cmp(&since(a))));
    let mut lines: Vec<String> = rows.iter().map(|r| row_line(r, rank(r) == 0)).collect();
    if let Some(reg) = crate::registry() {
        lines.extend(
            reg.path_projects()
                .iter()
                .map(|p| format!("new:{p}\tnew session in {p}")),
        );
    }
    lines
}

/// One session's picker row.
fn row_line(r: &Value, paged: bool) -> String {
    let empty = Value::Str(String::new());
    let doing = flat(&r.or("doing", &empty).text());
    format!(
        "pane:{}\t{}{}  {}  {}  {}",
        r.at("pane").text(),
        if paged { "paged  " } else { "" },
        r.at("target").text(),
        r.at("status").text(),
        r.or("project", &empty).text(),
        doing.chars().take(DOING_CHARS).collect::<String>()
    )
}

/// jq's `gsub("[\t\n]+"; " ")`: each run of tabs and newlines one space.
fn flat(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_run = false;
    for c in s.chars() {
        let blank = c == '\t' || c == '\n';
        if !blank {
            out.push(c);
        } else if !in_run {
            out.push(' ');
        }
        in_run = blank;
    }
    out
}

/// `send --to <target> [text...]`: the text from the arguments, else stdin.
fn send_cli(argv: &[String]) -> i32 {
    let mut to = String::new();
    let mut rest = argv;
    while let Some(a) = rest.first() {
        match a.as_str() {
            "--to" => {
                to = rest.get(1).cloned().unwrap_or_default();
                rest = rest.get(2..).unwrap_or_default();
            }
            "--" => {
                rest = &rest[1..];
                break;
            }
            _ => break,
        }
    }
    if to.is_empty() {
        return die("send: --to <target> (see --help)");
    }
    let text = if rest.is_empty() {
        fleet_base::stdin().trim_end_matches('\n').to_string()
    } else {
        rest.join(" ")
    };
    send::send(&to, &text).print()
}

/// fzf over the targets for the take in `file` (removed once read); Enter sends, and the outcome
/// is a toast, since the picker's window closes with it.
fn pick(file: &str) -> i32 {
    let Ok(raw) = std::fs::read_to_string(file) else {
        return die(&format!("pick: no take file: {file}"));
    };
    let _ = std::fs::remove_file(file);
    let text = raw.trim_end_matches('\n');
    let target = choose(&targets(), &fold(text, HEADER_COLS));
    if target.is_empty() {
        toast("Voice: not sent", RECOVER);
        return 0;
    }
    let said = send::send(&target, text);
    let out = said.joined();
    match said.rc {
        0 => toast("Voice: sent", &out),
        3 => toast("Voice: not submitted", &out),
        4 => toast("Voice: queued, not started", &out),
        _ => toast("Voice: not sent", &format!("{RECOVER}\n{out}")),
    }
    said.rc
}

/// The first field of the row the human picks in fzf, "" when they pick none.
fn choose(rows: &[String], header: &str) -> String {
    let mut c = Command::new("fzf");
    c.args([
        "--delimiter",
        "\t",
        "--with-nth",
        "2",
        "--no-sort",
        "--header-first",
        "--header",
        header,
    ])
    .args(["--prompt", "say it to > "])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped());
    let Ok(mut child) = fleet_base::spawn(&mut c) else {
        return String::new();
    };
    if let Some(mut w) = child.stdin.take() {
        let _ = w.write_all(
            rows.iter()
                .map(|r| format!("{r}\n"))
                .collect::<String>()
                .as_bytes(),
        );
    }
    match child.wait_with_output() {
        Ok(o) if o.status.success() => {
            let out = String::from_utf8_lossy(&o.stdout);
            out.lines()
                .next()
                .map_or("", |l| fleet_base::field(l, 0))
                .to_string()
        }
        _ => String::new(),
    }
}

/// `fold -s -w <cols>`: each line broken to at most `cols` characters, after its last blank in
/// the span when it has one.
fn fold(text: &str, cols: usize) -> String {
    let mut out = Vec::new();
    for line in text.split('\n') {
        let mut rest: Vec<char> = line.chars().collect();
        while rest.len() > cols {
            let cut = rest[..cols]
                .iter()
                .rposition(|c| *c == ' ')
                .map_or(cols, |i| i + 1);
            out.push(rest.drain(..cut).collect::<String>());
        }
        out.push(rest.into_iter().collect());
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_breaks_after_a_blank_or_at_the_width() {
        assert_eq!(fold("aaa bbb ccc", 8), "aaa bbb \nccc");
        assert_eq!(fold("abcdefghij", 4), "abcd\nefgh\nij");
        assert_eq!(fold("short\nlines", 10), "short\nlines");
    }

    #[test]
    fn a_row_flattens_its_doing_and_marks_the_paged_session() {
        let r = fleet_base::json::parse(
            r#"{"pane":"hub/%5","target":"hub/e:1","status":"busy","doing":"a\tb\n\nc"}"#,
        )
        .unwrap();
        assert_eq!(
            row_line(&r, true),
            "pane:hub/%5\tpaged  hub/e:1  busy    a b c"
        );
    }
}
