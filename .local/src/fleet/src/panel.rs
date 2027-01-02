//! The fzf panel shell the Rust panels share (questions now, the hub popups next): the palette,
//! fzf's base options, the preview layout (panel-lib.sh's, the same file and cycle), the transform
//! handler's footer fitted to the list column, and the warn-and-die every panel reports through.

use std::process::{Command, Stdio};

/// panel-palette.sh's colours, every one empty under PANEL_NO_COLOR or NO_COLOR.
pub struct Palette {
    pub sel: &'static str,
    pub inp: &'static str,
    pub err: &'static str,
    pub dim: &'static str,
    pub bold: &'static str,
    pub faint: &'static str,
    pub off: &'static str,
}

pub fn palette() -> Palette {
    if fleet_base::env_set("PANEL_NO_COLOR").is_some() || fleet_base::env_set("NO_COLOR").is_some()
    {
        return Palette {
            sel: "",
            inp: "",
            err: "",
            dim: "",
            bold: "",
            faint: "",
            off: "",
        };
    }
    Palette {
        sel: "\x1b[1;32m",
        inp: "\x1b[1;33m",
        err: "\x1b[1;31m",
        dim: "\x1b[90m",
        bold: "\x1b[1m",
        faint: "\x1b[2m",
        off: "\x1b[0m",
    }
}

/// The glyphs every surface shares (panel-palette.sh G_*): needs you, working, healthy, idle.
pub const G_ATTN: &str = "!";
pub const G_BUSY: &str = "~";
pub const G_OK: &str = "\u{2713}";
pub const G_IDLE: &str = "\u{b7}";

/// This binary as a shell word, for the actions fzf runs back; `panel` when its path is unknown.
pub fn me(panel: &str) -> String {
    let p = fleet_base::checkout::own_exe()
        .map_or_else(|_| panel.to_string(), |p| p.display().to_string());
    shell_word(&p)
}

/// fzf's options every panel opens with (panel_fzf_opts, then panel_fzf_table).
pub const FZF_BASE: [&str; 8] = [
    "--ansi",
    "--reverse",
    "--border",
    "--color=16",
    "--cycle",
    "--no-sort",
    "--wrap",
    "--delimiter=\t",
];

/// `$HOME/.local/bin` on PATH, as every panel's children (agent-panel, kblab) need under a popup.
/// The process's own environment, as [`fleet_base::which`] and every child at any depth read it: a panel
/// calls this first, before it starts a thread.
pub fn ensure_local_bin() {
    let home = fleet_base::var("HOME");
    let bin = format!("{home}/.local/bin");
    let path = fleet_base::var("PATH");
    if !path.split(':').any(|d| d == bin) {
        #[allow(
            clippy::disallowed_methods,
            reason = "`which` and every descendant read it; no thread has started yet"
        )]
        // SAFETY: a panel calls this before it starts a thread, so nothing else reads the environment.
        unsafe {
            std::env::set_var(
                "PATH",
                if path.is_empty() {
                    bin
                } else {
                    format!("{path}:{bin}")
                },
            );
        };
    }
}

/// `<panel>: <msg>` on stderr and in tmux's message line.
pub fn warn(panel: &str, msg: &str) {
    eprintln!("{panel}: {msg}");
    let mut cmd = Command::new("tmux");
    cmd.args(["display-message", &format!("{panel}: {msg}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = fleet_base::status(&mut cmd);
}

/// [`warn`], then the exit code 1, for a verb that stops on it.
pub fn fail(panel: &str, msg: &str) -> i32 {
    warn(panel, msg);
    1
}

/// The preview scroll keys every panel gets (panel-lib.sh PANEL_SCROLL_BINDS).
pub const SCROLL_BINDS: &str = "ctrl-d:preview-half-page-down,ctrl-u:preview-half-page-up,page-down:preview-page-down,page-up:preview-page-up";

/// Where a panel keeps the layout ctrl-/ last left it in, one word (panel-lib.sh panel_layout_file).
fn layout_file(panel: &str) -> std::path::PathBuf {
    let base = fleet_base::env_set("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(&fleet_base::var("HOME")).join(".local/state"));
    base.join("panels").join(format!("{panel}.layout"))
}

/// The --preview-window value of a layout: stacked is the card below, side beside, hidden stacked
/// with the card off, so the window has a shape to come back in.
fn layout_spec(layout: &str) -> Option<&'static str> {
    match layout {
        "stacked" => Some("down,60%,border-top,wrap"),
        "side" => Some("right,65%,border-left,wrap"),
        "hidden" => Some("down,60%,border-top,wrap,hidden"),
        _ => None,
    }
}

/// The preview layout's fzf arguments, the same in every panel (panel-lib.sh panel_fzf_layout): the
/// window it opens with (the saved layout, else $PANEL_LAYOUT, else `default`), ctrl-/ running
/// `<cycle>` (a transform that prints `layout_next`), and the card's scroll keys.
pub fn layout_args(panel: &str, default: &str, cycle: &str) -> Result<Vec<String>, String> {
    let file = layout_file(panel);
    let saved = std::fs::read_to_string(&file).unwrap_or_default();
    let saved = saved.trim();
    let first = if !saved.is_empty() {
        saved.to_string()
    } else {
        fleet_base::env_set("PANEL_LAYOUT").unwrap_or_else(|| default.to_string())
    };
    let first = if first.is_empty() {
        "stacked".to_string()
    } else {
        first
    };
    let Some(spec) = layout_spec(&first) else {
        return Err(format!(
            "unknown layout: {first} (stacked, side or hidden; saved in {}?)",
            file.display()
        ));
    };
    Ok(vec![
        format!("--preview-window={spec}"),
        format!("--bind=ctrl-/:transform({cycle})"),
        format!("--bind={SCROLL_BINDS}"),
    ])
}

/// ctrl-/'s transform: the next step of stacked -> side -> hidden -> stacked as an fzf action,
/// saved as the panel's layout. The step fzf is on comes from the preview geometry it exports: no
/// columns is hidden, a card under three quarters of fzf's width is side.
pub fn layout_next(panel: &str) -> String {
    let num = |k: &str| fleet_base::var(k).trim().parse::<i64>().unwrap_or(0);
    let next = next_layout(num("FZF_COLUMNS"), num("FZF_PREVIEW_COLUMNS"));
    let file = layout_file(panel);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // lossy: a lost layout only opens next time on the default one (and a warning here, inside
    // fzf's transform, would garble the screen).
    let _ = std::fs::write(&file, format!("{next}\n"));
    format!(
        "change-preview-window({})",
        layout_spec(next).unwrap_or_default()
    )
}

fn next_layout(cols: i64, preview: i64) -> &'static str {
    if preview == 0 {
        "stacked"
    } else if preview * 4 < cols * 3 {
        "hidden"
    } else {
        "side"
    }
}

/// A word as bash's `printf %q` leaves a plain one: bare when every byte is safe, else quoted.
pub fn shell_word(s: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_./:@%+=,-".contains(c);
    if !s.is_empty() && s.chars().all(safe) {
        s.to_string()
    } else {
        fleet_base::quoted(s)
    }
}

/// The list column's width from the geometry fzf exports to a transform: side by side (the card
/// under three quarters of fzf's width) what the card leaves, stacked or hidden the panel's;
/// outside fzf nothing is folded.
pub fn list_cols() -> i64 {
    let num = |k: &str| fleet_base::var(k).trim().parse::<i64>().unwrap_or(0);
    cols_of(num("FZF_COLUMNS"), num("FZF_PREVIEW_COLUMNS"))
}

fn cols_of(c: i64, p: i64) -> i64 {
    if c <= 0 {
        1000
    } else if p > 0 && p * 4 < c * 3 {
        c - p - 5
    } else {
        c - 4
    }
}

/// `text` on as many lines as the list column needs: broken between " . " parts first, then
/// at spaces (fold -s), trailing spaces trimmed.
pub fn fit(text: &str) -> String {
    fit_to(text, list_cols())
}

pub fn fit_to(text: &str, w: i64) -> String {
    let w = w.max(1) as usize;
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut cur = String::new();
        let mut joined: Vec<String> = Vec::new();
        for (i, part) in line.split(" . ").enumerate() {
            let c = if i == 0 {
                part.to_string()
            } else {
                format!("{cur} . {part}")
            };
            if i == 0 || c.chars().count() <= w || cur.is_empty() {
                cur = c;
            } else {
                joined.push(std::mem::replace(&mut cur, part.to_string()));
            }
        }
        joined.push(cur);
        for l in joined {
            out.extend(
                fold(&l, w)
                    .into_iter()
                    .map(|s| s.trim_end_matches(' ').to_string()),
            );
        }
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out.join("\n")
}

/// `fold -s -w w`: a line longer than `w` broken after its last space within `w`, or at `w`.
fn fold(line: &str, w: usize) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    while chars.len() - start > w {
        let window = &chars[start..start + w];
        let cut = window.iter().rposition(|c| *c == ' ').map_or(w, |p| p + 1);
        out.push(chars[start..start + cut].iter().collect());
        start += cut;
    }
    out.push(chars[start..].iter().collect());
    out
}

/// The text with every `~` dropped, so it can sit inside an fzf `~...~` action argument.
pub fn tilde(s: &str) -> String {
    s.replace('~', "")
}

/// fzf's `change-footer` to `text`, fitted.
pub fn footer(text: &str) -> String {
    format!("change-footer~{}~", tilde(&fit(text)))
}

/// Text with its ANSI colour codes taken out (`\e[...m`).
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("\x1b[") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let n = after
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b';')
            .count();
        if after.as_bytes().get(n) == Some(&b'm') {
            rest = &after[n + 1..];
        } else {
            out.push_str("\x1b[");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_cols_follow_the_layout() {
        assert_eq!(cols_of(0, 0), 1000);
        assert_eq!(cols_of(100, 60), 35);
        assert_eq!(cols_of(100, 80), 96);
        assert_eq!(cols_of(100, 0), 96);
    }

    #[test]
    fn fit_breaks_at_parts_then_spaces() {
        assert_eq!(fit_to("one . two . three", 1000), "one . two . three");
        assert_eq!(fit_to("one . two . three", 9), "one . two\nthree");
        // fold -s breaks after the last space inside the width: printf 'aaaa bbbb cccc' | fold -s -w 9
        assert_eq!(fit_to("aaaa bbbb cccc", 9), "aaaa\nbbbb cccc");
        assert_eq!(fit_to("abcdefghij", 4), "abcd\nefgh\nij");
    }

    #[test]
    fn shell_word_quotes_only_what_needs_it() {
        assert_eq!(shell_word("/a/b-c.d"), "/a/b-c.d");
        assert_eq!(shell_word("a b"), "'a b'");
        assert_eq!(shell_word(""), "''");
    }

    #[test]
    fn strip_ansi_takes_colour_codes_only() {
        assert_eq!(strip_ansi("\x1b[1;33mLIVE\x1b[0m x"), "LIVE x");
        assert_eq!(strip_ansi("a\x1b[Kb"), "a\x1b[Kb");
    }

    #[test]
    fn layout_cycles_stacked_side_hidden() {
        // The card full width is stacked, so side next; a narrower one is side, so hidden next.
        assert_eq!(next_layout(100, 90), "side");
        assert_eq!(next_layout(100, 60), "hidden");
        assert_eq!(next_layout(100, 0), "stacked");
        assert_eq!(
            layout_spec("hidden"),
            Some("down,60%,border-top,wrap,hidden")
        );
        assert_eq!(layout_spec("bogus"), None);
    }
}
