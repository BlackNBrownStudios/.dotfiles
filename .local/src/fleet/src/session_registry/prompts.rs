//! `prompts`, `_jump` and `_read`: every prompt the human typed in a session, and a way back to
//! one, in the session's live pane or in less.

use super::reg;
use super::Env;
use fleet_base::json::{self, Value};
use std::io::IsTerminal;
use std::process::{Command, Stdio};

/// The characters of a prompt its row keeps: fzf wraps a long row and searches all of it.
const ROW: usize = 400; // mechanism: about three rows of the popup

/// One typed prompt: the utc stamp (`claude-recall show`'s USER headers carry it), the row shown
/// (local time, then the prompt on one line) and the needle `_jump` searches the pane for.
struct Prompt {
    utc: String,
    row: String,
    needle: String,
}

/// The prompt text of record `v`, or None for one nobody typed: tool results, sidechains, meta
/// records, compaction summaries, harness notices (agent-core's table) and bash output. A slash
/// command shows as its name and arguments, a `!cmd` as `! cmd`.
fn typed(v: &Value, harness: &[String]) -> Option<String> {
    if v.str_at("type") != "user"
        || v.at("isSidechain").truthy()
        || v.at("isMeta").truthy()
        || v.at("isCompactSummary").truthy()
        || matches!(v.at("timestamp"), Value::Null)
    {
        return None;
    }
    let c = v.at("message").at("content");
    let t = match c {
        Value::Str(s) => s.clone(),
        Value::Arr(items) => items
            .iter()
            .filter(|i| i.str_at("type") == "text")
            .map(|i| i.str_at("text").to_string())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    };
    let lead = t.trim_start();
    let p = if t.contains("<command-name>") {
        let name = between(&t, "<command-name>", "</command-name>").unwrap_or("");
        let args = between(&t, "<command-args>", "</command-args>").unwrap_or("");
        format!("{name} {args}")
    } else if lead.starts_with("<bash-std") || harness.iter().any(|h| lead.starts_with(h.as_str()))
    {
        String::new()
    } else if lead.starts_with("<bash-input>") {
        format!(
            "! {}",
            t.replace("<bash-input>", "").replace("</bash-input>", "")
        )
    } else {
        t
    };
    (!p.trim().is_empty()).then_some(p)
}

/// The text between the first `open` and the first `close` after it.
fn between<'a>(t: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let from = t.find(open)? + open.len();
    let len = t[from..].find(close)?;
    Some(&t[from..from + len])
}

/// `t` cut at its `<pasted_content ...>` and `</pasted_content ...>` tags: each piece, and whether it
/// was pasted.
fn pieces(t: &str) -> Vec<(bool, &str)> {
    let (mut out, mut rest, mut pasted) = (Vec::new(), t, false);
    while let Some(i) = ["<pasted_content", "</pasted_content"]
        .iter()
        .filter_map(|tag| rest.find(tag))
        .min()
    {
        let Some(j) = rest[i..].find('>') else { break };
        out.push((pasted, &rest[..i]));
        pasted = !rest[i..].starts_with("</");
        rest = &rest[i + j + 1..];
    }
    out.push((pasted, rest));
    out
}

/// A table border or rule, as a paste from a terminal carries them.
fn border(c: char) -> bool {
    ('\u{2500}'..='\u{257f}').contains(&c)
}

/// The prompt as its row shows it, on one line: the human's own words, then what they pasted, with
/// no table borders, so a paste never hides the words typed with it.
fn shown(p: &str) -> String {
    let all = pieces(p);
    let side = |pasted| all.iter().filter(move |x| x.0 == pasted).map(|x| x.1);
    let text = side(false).chain(side(true)).collect::<Vec<_>>().join(" ");
    collapse(&text.replace(border, " ")).trim().to_string()
}

/// `s` with each run of whitespace one space, as jq's `gsub("\\s+"; " ")` leaves it (ends kept).
fn collapse(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if !c.is_whitespace() {
            out.push(c);
        } else if !out.ends_with(' ') || out.is_empty() {
            out.push(' ');
        }
    }
    out
}

/// The needle: the prompt's first line with a word in it, from past any table border, cut to 40
/// characters, trailing `;` and space dropped (tmux reads a trailing `;` as a command separator). A
/// pane narrower than it wraps it and misses.
fn needle(p: &str) -> String {
    let text: String = pieces(p).iter().map(|x| x.1).collect();
    let first = text
        .lines()
        .find(|l| l.contains(char::is_alphanumeric))
        .unwrap_or(text.trim())
        .trim_start_matches(|c: char| border(c) || c.is_whitespace())
        .replace('\t', " ");
    let cut = reg::chars(&first, 40); // mechanism: fits one row of any pane wide enough to read
    cut.trim_end_matches(|c: char| c == ';' || c.is_whitespace())
        .to_string()
}

/// The prompts the human typed in transcript `text`, in order: the user records, and the messages
/// sent while the session worked, which the harness stores as attachments (`queued_prompt`).
fn rows(text: &str, harness: &[String]) -> Vec<Prompt> {
    text.lines()
        .filter_map(|line| {
            let v = json::parse(line)?;
            let p = typed(&v, harness).or_else(|| agent_core::transcript::queued_prompt(line))?;
            let ts = v.str_at("timestamp");
            let head = ts.get(..19).unwrap_or(ts);
            let when = fleet_base::clock::iso_epoch(&format!("{head}Z"))
                .map(fleet_base::clock::local_md_hm)?;
            Some(Prompt {
                utc: head.replacen('T', " ", 1),
                row: format!("{when}  {}", reg::chars(&shown(&p), ROW)),
                needle: needle(&p),
            })
        })
        .collect()
}

/// The prompt rows of session `id`'s transcript, each field @tsv-escaped as fzf hands them back.
fn prompt_rows(env: &Env, id: &str) -> Result<Vec<[String; 3]>, i32> {
    let harness = agent_core::prefixes::harness_prefixes();
    if harness.is_empty() {
        eprintln!("sessions: no harness notices (agent-core's harness table is empty)");
        return Err(1);
    }
    let Some(t) = reg::transcript_path(env, id) else {
        eprintln!("sessions: no transcript for {}", reg::chars(id, 8));
        return Err(1);
    };
    let text = std::fs::read_to_string(t).unwrap_or_default();
    Ok(rows(&text, harness)
        .into_iter()
        .map(|p| [p.utc, p.row, p.needle].map(|f| json::tsv_escape(&f)))
        .collect())
}

/// `prompts <id|prefix>`: a terminal gets an fzf window over the prompts (each word a substring,
/// ANDed), where enter jumps to one in the live pane and ctrl-r reads the session from it in
/// less; a pipe gets the plain list. `prompts --pane <pane>` (Alt+u) is the session running there.
pub(crate) fn prompts(env: &Env, args: &[String]) -> i32 {
    let arg = |i: usize| args.get(i).map_or("", String::as_str);
    let id = match arg(0) {
        "" => return 0, // ctrl-t on an empty result list
        "--pane" => match super::resume::pane_session(arg(1)) {
            Some(id) => id,
            None => {
                crate::panel::warn("sessions", &format!("no live session in pane {}", arg(1)));
                return 1;
            }
        },
        want => match reg::resolve_id(env, want) {
            Ok(id) => id,
            Err(()) => return 1,
        },
    };
    let rows = match prompt_rows(env, &id) {
        Ok(r) => r,
        Err(rc) => return rc,
    };
    if rows.is_empty() {
        return 0;
    }
    if !std::io::stdout().is_terminal() || crate::which("fzf").is_none() {
        for r in &rows {
            println!("{}", r[1]);
        }
        return 0;
    }
    let me = crate::quoted(&env.me.display().to_string());
    let body: String = rows.iter().map(|r| format!("{}\n", r.join("\t"))).collect();
    let mut cmd = Command::new("fzf");
    cmd.args([
        "--delimiter=\t",
        "--with-nth=2",
        "--wrap",
        "--no-sort",
        "--tac",
        "--exact",
        "--ignore-case",
        &format!("--bind=enter,left-click:execute({me} _jump {id} {{1}} {{3}})"),
        &format!("--bind=ctrl-r:execute({me} _read {id} {{1}})"),
        "--prompt=prompt> ",
        "--header=enter or click: jump to it in the pane | ctrl-r read from here | esc back | to carry on: resume, then Esc Esc",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::null());
    if let Ok(mut child) = fleet_base::spawn(&mut cmd) {
        if let Some(mut stdin) = child.stdin.take() {
            std::thread::spawn(move || {
                let _ = std::io::Write::write_all(&mut stdin, body.as_bytes());
            });
        }
        let _ = child.wait();
    }
    0
}

/// `_read <id> <utc>`: the whole session in less, opened at that prompt.
pub(crate) fn read(id: &str, utc: &str) -> i32 {
    let mut cmd = Command::new("sh");
    cmd.args([
        "-c",
        r#""$0" show "$1" 2>&1 | less -R -p "^USER $2""#,
        &Env::recall(),
        id,
        utc,
    ]);
    fleet_base::status(&mut cmd).map_or(1, crate::rc_of)
}

/// `_jump <id> <utc> <needle>`: for a session open in a pane of this tmux server, go to the pane,
/// put it in copy mode and search its scrollback back from the bottom for the prompt, then close
/// the popup this runs in. A session open nowhere, or a failed tmux call, reads in less instead.
/// A needle later prompts repeat ("continue", "yes") is searched again once per later repeat, so
/// the pick lands on its own copy.
pub(crate) fn jump(env: &Env, args: &[String]) -> i32 {
    use super::resume::tmux;
    let arg = |i: usize| args.get(i).map_or("", String::as_str);
    let (id, utc, needle) = (arg(0), arg(1), arg(2));
    let at = super::resume::session_pane(id);
    let Some((win, pane)) = at
        .as_ref()
        .map(|(win, pane)| (win.as_str(), pane.as_str()))
        .filter(|_| !needle.is_empty())
    else {
        return read(id, utc);
    };
    let session = win.split(':').next().unwrap_or(win);
    // @tsv doubled each backslash in the needle; the screen has one.
    let text = needle.replace("\\\\", "\\");
    let go = [
        ["select-window", "-t", win, ";"].as_slice(),
        &["select-pane", "-t", pane, ";"],
        &["switch-client", "-t", session, ";"],
        &["copy-mode", "-t", pane, ";"],
        &["send-keys", "-t", pane, "-X", "history-bottom", ";"],
        &[
            "send-keys",
            "-t",
            pane,
            "-X",
            "search-backward-text",
            text.as_str(),
        ],
    ]
    .concat();
    if !tmux(&go) {
        return read(id, utc);
    }
    let later = later_repeats(env, id, utc, needle);
    if later > 0 {
        let n = later.to_string();
        tmux(&["send-keys", "-t", pane, "-N", &n, "-X", "search-again"]);
    }
    // Close the popup this runs in (Alt+u or Prefix+R); with none open it does nothing.
    tmux(&["display-popup", "-C"]);
    0
}

/// How many prompts after the one at `utc` have the same needle.
fn later_repeats(env: &Env, id: &str, utc: &str, needle: &str) -> usize {
    prompt_rows(env, id).map_or(0, |rows| {
        rows.iter()
            .skip_while(|r| r[0] != utc)
            .skip(1)
            .filter(|r| r[2] == needle)
            .count()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h() -> Vec<String> {
        vec![
            "<local-command-stdout>".into(),
            "<task-notification>".into(),
        ]
    }

    #[test]
    fn a_slash_command_shows_as_its_name_and_args() {
        let v = json::parse(r#"{"type":"user","timestamp":"2026-11-20T10:40:00.000Z","message":{"content":"<command-message>fix-ci</command-message>\n<command-name>/fix-ci</command-name>\n<command-args>2861 <b>red</b>\nnow</command-args>"}}"#).unwrap();
        assert_eq!(
            collapse(&typed(&v, &h()).unwrap()),
            "/fix-ci 2861 <b>red</b> now"
        );
    }

    #[test]
    fn notices_tool_results_and_meta_are_not_typed() {
        for l in [
            r#"{"type":"user","timestamp":"t","message":{"content":"<task-notification>x</task-notification>"}}"#,
            r#"{"type":"user","timestamp":"t","message":{"content":[{"type":"tool_result","content":"x"}]}}"#,
            r#"{"type":"user","isMeta":true,"timestamp":"t","message":{"content":"x"}}"#,
            r#"{"type":"user","timestamp":"t","message":{"content":"<bash-stdout>x</bash-stdout>"}}"#,
        ] {
            assert_eq!(typed(&json::parse(l).unwrap(), &h()), None, "{l}");
        }
        let bang = json::parse(r#"{"type":"user","timestamp":"t","message":{"content":"<bash-input>git status</bash-input>"}}"#).unwrap();
        assert_eq!(typed(&bang, &h()).as_deref(), Some("! git status"));
    }

    #[test]
    fn a_row_shows_the_typed_words_first_and_no_table_borders() {
        assert_eq!(
            shown("<pasted_content id=\"1\">\n\u{2500}\u{2500}\u{253c}\n \u{2502} Row \u{2502} PR</pasted_content id=\"1\">\nis this done?"),
            "is this done? Row PR"
        );
        assert_eq!(shown("a <pasted_content"), "a <pasted_content");
    }

    #[test]
    fn the_needle_is_the_first_line_with_a_word() {
        assert_eq!(needle("  make the labels;\nshow"), "make the labels");
        assert_eq!(
            needle("\u{2500}\u{2500}\u{2524}\n  \u{2502} Agents waiting \u{2502} 3\n and this?"),
            "Agents waiting \u{2502} 3"
        );
        assert_eq!(
            needle("<pasted_content id=\"1\">\n\n  Asus: a problem\n</pasted_content>\nhm"),
            "Asus: a problem"
        );
        assert_eq!(needle(" ?? "), "??");
    }

    #[test]
    fn a_message_sent_while_the_session_worked_is_a_row() {
        let line = |kind: &str, mode: &str| {
            format!(
                r#"{{"type":"attachment","timestamp":"2026-11-20T10:57:00.000Z","attachment":{{"type":"queued_command","prompt":"ok yes","commandMode":"{mode}","origin":{{"kind":"{kind}"}}}}}}"#
            )
        };
        let text = [
            line("human", "prompt"),
            line("peer", "prompt"),
            line("task-notification", "task-notification"),
        ]
        .join("\n");
        let got = rows(&text, &h());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].utc, "2026-11-20 10:57:00");
        assert!(got[0].row.ends_with("  ok yes"));
    }
}
