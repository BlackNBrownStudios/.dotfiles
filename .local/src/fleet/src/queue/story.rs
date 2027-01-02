//! An add's story row: the board row an item closes when it lands, filed, linked or looked up
//! through `notes ptask` (the rows' one writer). `agent-queue store` reaches it through storyops;
//! add.rs calls the steps directly, and add --plan (planrun.rs) the ops. This file holds
//! what the rest share: the notes runner, a row's words and brief, the board a project's rows go on;
//! storyfile files and links a row, storyprio reads priorities and the rows a task names.
//!
//! Every function reads and writes `notes` through the [`Notes`] trait, so a test answers it with
//! a fake and no program runs. A function says what it prints (`out`, the lines a caller reads)
//! and what it warns of (`err`) in a [`Said`]; none stops an add: the bash functions returned 0
//! on every path that files nothing, and a refusal is an `Err` carrying `die`'s message.

use super::board::NOTES;
use super::writers;
use crate::queue_item::Item;
use fleet_base::json::{self, Value};
use project_map::Registry;
use std::process::{Command, Stdio};

/// What a call prints for its caller and what it warns of on stderr, a line each.
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    pub out: Vec<String>,
    pub err: Vec<String>,
    /// notes' own line when the board's intake turned the row away (file_story's `gated`, or a kept
    /// row's `inbox`): the refusal says it, since notes' output is read, never printed.
    pub refused: String,
}

/// What one notes call adds to its arguments.
#[derive(Default)]
pub struct Extra<'a> {
    pub env: Vec<(&'a str, &'a str)>,
    pub stdin: Option<&'a str>,
    /// stderr joins stdout, as `2>&1` did; else it is dropped.
    pub merged: bool,
}

/// The notes CLI as the story row uses it.
pub trait Notes {
    /// Whether notes is on the PATH (`command -v notes`).
    fn present(&self) -> bool;
    /// `notes [--profile <prof>] <args>`: its exit (127 when it cannot start) and its output with the
    /// trailing newlines cut, as `$(...)` reads it.
    fn call(&self, prof: &str, args: &[&str], x: &Extra) -> (i32, String);
    /// writers::gate_row: the command to run by hand, and whether the tags went on.
    fn gate(&self, row: &str, prof: &str, lane: &str, tags: &[String]) -> (String, bool);
}

/// The real notes.
pub struct Real;

impl Notes for Real {
    fn present(&self) -> bool {
        writers::on_path(NOTES)
    }

    fn call(&self, prof: &str, args: &[&str], x: &Extra) -> (i32, String) {
        let mut cmd = Command::new(NOTES);
        if !prof.is_empty() {
            cmd.args(["--profile", prof]);
        }
        cmd.args(args);
        exec(cmd, x)
    }

    fn gate(&self, row: &str, prof: &str, lane: &str, tags: &[String]) -> (String, bool) {
        writers::gate_row(row, prof, lane, tags)
    }
}

/// Run `cmd` with the call's env and stdin: its exit (127 when it cannot start, 128 + the signal that
/// killed it) and its stdout with the trailing newlines cut, stderr joined when `merged`, else dropped.
pub(super) fn exec(mut cmd: Command, x: &Extra) -> (i32, String) {
    for (k, v) in &x.env {
        cmd.env(k, v);
    }
    cmd.stdin(if x.stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    let ended = |rc: Option<i32>, out: &[u8]| {
        (
            rc.unwrap_or(127),
            String::from_utf8_lossy(out)
                .trim_end_matches('\n')
                .to_string(),
        )
    };
    if !x.merged {
        cmd.stdout(Stdio::piped()).stderr(Stdio::null());
        let Ok(mut child) = fleet_base::spawn(&mut cmd) else {
            return (127, String::new());
        };
        feed(&mut child, x.stdin);
        return match child.wait_with_output() {
            Ok(o) => ended(status_code(&o.status), &o.stdout),
            Err(_) => (127, String::new()),
        };
    }
    let Ok((mut rd, wr)) = std::io::pipe() else {
        return (127, String::new());
    };
    let Ok(wr2) = wr.try_clone() else {
        return (127, String::new());
    };
    cmd.stdout(wr).stderr(wr2);
    let spawned = fleet_base::spawn(&mut cmd);
    // The command holds the write ends: dropped, the read below ends when the child does.
    drop(cmd);
    let Ok(mut child) = spawned else {
        return (127, String::new());
    };
    feed(&mut child, x.stdin);
    let mut buf = Vec::new();
    let _ = std::io::Read::read_to_end(&mut rd, &mut buf);
    let rc = child.wait().ok().and_then(|s| status_code(&s));
    ended(rc, &buf)
}

fn status_code(s: &std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    s.code().or_else(|| s.signal().map(|n| 128 + n))
}

/// Write the call's stdin and close it, so a child that reads it ends.
fn feed(child: &mut std::process::Child, input: Option<&str>) {
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = std::io::Write::write_all(&mut stdin, text.as_bytes());
    }
}

/// The text after the last newline: `${out##*$'\n'}`.
pub(super) fn last_line(s: &str) -> &str {
    s.rsplit('\n').next().unwrap_or(s)
}

pub(super) fn call(n: &dyn Notes, prof: &str, args: &[&str]) -> (i32, String) {
    n.call(prof, args, &Extra::default())
}

pub(super) fn merged(n: &dyn Notes, prof: &str, args: &[&str]) -> (i32, String) {
    n.call(
        prof,
        args,
        &Extra {
            merged: true,
            ..Extra::default()
        },
    )
}

// ---------------------------------------------------------------------------------------------
// A row's words and brief

/// `<!--...-->` of one line, each marker whole: its text has no `>` before the closing `-->`.
pub(crate) fn cut_markers(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find("<!--") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 4..];
        match after.find('>') {
            Some(j) if j >= 2 && after[..j].ends_with("--") => rest = &after[j + 1..],
            _ => {
                out.push_str("<!--");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Where the `#tag` at `h` ends (`#`, an ASCII letter, then `[A-Za-z0-9_/:.-]*`), if one starts there.
pub(super) fn tag_end(cs: &[char], h: usize) -> Option<usize> {
    if cs.get(h) != Some(&'#') || !cs.get(h + 1).is_some_and(char::is_ascii_alphabetic) {
        return None;
    }
    let tag_char = |c: &&char| c.is_ascii_alphanumeric() || "_/:.-".contains(**c);
    Some(h + 2 + cs[h + 2..].iter().take_while(tag_char).count())
}

/// One line without markers or `#tag`s, its spaces squeezed and its ends trimmed: the sed of bare_words.
fn bare_line(line: &str) -> String {
    let s = cut_markers(line);
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let end = if i == 0 { tag_end(&chars, 0) } else { None }
            .or_else(|| (chars[i] == ' ').then(|| tag_end(&chars, i + 1)).flatten());
        if let Some(e) = end {
            i = e;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    let mut squeezed = String::new();
    for c in out.chars() {
        if c == ' ' && squeezed.ends_with(' ') {
            continue;
        }
        squeezed.push(c);
    }
    let s = squeezed.strip_prefix(' ').unwrap_or(&squeezed);
    s.strip_suffix(' ').unwrap_or(s).to_string()
}

/// bare_words: each line without markers or #tags, a row's words as the board compares them.
pub fn bare_words(text: &str) -> String {
    text.split('\n')
        .map(bare_line)
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end_matches('\n')
        .to_string()
}

/// row_brief: the brief a row holds for the task `body`: the body whole, markers off (an unclosed one cut at
/// its opener), less its first line when that line is the row's own words.
pub fn row_brief(words: &str, body: &str) -> String {
    let lines: Vec<String> = body
        .split('\n')
        .map(|l| {
            let l = cut_markers(l);
            let l = l.find("<!--").map_or(l.as_str(), |i| &l[..i]).to_string();
            match l.rfind("-->") {
                Some(i) => l[i + 3..].to_string(),
                None => l,
            }
        })
        .collect();
    let body = lines.join("\n").trim_end_matches('\n').to_string();
    let (first, rest) = body.split_once('\n').unwrap_or((&body, ""));
    if bare_words(first) == bare_words(words) {
        rest.trim_end_matches('\n').to_string()
    } else {
        body
    }
}

// ---------------------------------------------------------------------------------------------
// The board a project's rows go on

/// `(board, lab profile, row code)` of the sheet a project's rows go on: the project its `owner` names,
/// else its `board`, else its own; profile and code are empty when that board has no sheet.
pub fn project_board(reg: &Registry, project: &str) -> (String, String, String) {
    let named = |t: &str| -> Option<String> {
        let v = reg.tracker(project)?.get(t)?;
        if v.is_null() || v.as_bool() == Some(false) {
            return None;
        }
        Some(v.as_str().unwrap_or_default().to_string())
    };
    let board = named("owner")
        .or_else(|| named("board"))
        .unwrap_or_else(|| project.to_string());
    let field = |k: &str| -> String {
        reg.tracker(&board)
            .and_then(|t| t.get(k))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let (lab, code) = (field("lab"), field("code"));
    (board, lab, code)
}

pub(super) fn triple(a: &str, b: &str, c: &str) -> String {
    format!("{a}\t{b}\t{c}")
}

/// The open or started row `id` of `project` in a `notes board --json --id` feed.
pub(super) fn feed_row(feed: &str, project: &str, id: &str) -> Option<Value> {
    let v = json::parse(feed)?;
    v.at("rows")
        .items()
        .iter()
        .find(|r| {
            r.at("project").as_str() == Some(project)
                && r.at("id").as_str() == Some(id)
                && matches!(r.at("state").as_str(), Some("open" | "doing"))
        })
        .cloned()
}

/// `notes board --json --id <id>`: the output, none when notes fails or prints nothing.
pub(super) fn board_feed(n: &dyn Notes, id: &str) -> Option<String> {
    let (rc, out) = call(n, "", &["board", "--json", "--id", id]);
    (rc == 0 && !out.is_empty()).then_some(out)
}

/// `notes board --json`: the whole feed, none when notes fails or prints nothing.
pub(super) fn board_all(n: &dyn Notes) -> Option<Value> {
    let (rc, out) = call(n, "", &["board", "--json"]);
    if rc != 0 {
        return None;
    }
    json::parse(&out)
}

/// Every closed row: `notes board --done-days` takes a window, and this one is older than any board.
pub(super) const ALL_DONE_DAYS: &str = "3650";

/// [`board_all`] with the rows of each sheet's `## Waiting` after the board's own: a plan's gated
/// phases wait there, and the plain feed leaves them out (ar-11114).
pub(super) fn board_waiting(n: &dyn Notes) -> Option<Value> {
    with_waiting(n, &["board", "--json", "--waiting"])
}

/// What add --plan reads of the board: [`board_waiting`]'s `rows`, and in `done` every row closed done,
/// never a dropped one.
pub(super) fn board_of_plans(n: &dyn Notes) -> Option<Value> {
    let ask = ["board", "--json", "--waiting", "--done-days", ALL_DONE_DAYS];
    with_waiting(n, &ask)
}

/// What `agent-queue where` reads: [`board_of_plans`] plus each row aimed at a later release, so a
/// plan line naming a deferred row finds it.
pub(super) fn board_of_where(n: &dyn Notes) -> Option<Value> {
    let ask = [
        "board",
        "--json",
        "--waiting",
        "--later",
        "--done-days",
        ALL_DONE_DAYS,
    ];
    with_waiting(n, &ask)
}

/// The feed `ask` prints, its `waiting` and `later` rows moved behind `rows`.
fn with_waiting(n: &dyn Notes, ask: &[&str]) -> Option<Value> {
    let (rc, out) = call(n, "", ask);
    let Value::Obj(feed) = json::parse(&out).filter(|_| rc == 0)? else {
        return None;
    };
    // Moved, never cloned: the closed rows are most of a 25 MB feed.
    let (mut rows, mut waiting, mut done) = (Vec::new(), Vec::new(), Value::Null);
    for (k, v) in feed {
        match (k.as_str(), v) {
            ("rows", Value::Arr(a)) => rows = a,
            ("waiting" | "later", Value::Arr(mut a)) => waiting.append(&mut a),
            ("done", v) => done = v,
            _ => {}
        }
    }
    rows.append(&mut waiting);
    Some(Value::obj(vec![("rows", Value::Arr(rows)), ("done", done)]))
}

/// Whether a [`board_waiting`] row is held in its sheet's `## Waiting`.
pub(super) fn in_waiting(row: &Value) -> bool {
    row.at("section").as_str() == Some("waiting")
}

/// The slug of the first live item that works `board:id`, as live_owner's first line named it.
pub fn row_owner(items: &[Item], row: &str, own_plan: &str) -> Result<Option<String>, String> {
    let q = super::owners::Ask {
        kind: "row",
        value: row,
        me: "",
        own_plan,
        ..super::owners::Ask::default()
    };
    Ok(super::owners::owners(items, &q)?
        .first()
        .map(|i| i.slug.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::storytest::reg;

    #[test]
    fn a_projects_rows_go_on_its_owners_board_then_its_board_then_its_own() {
        let r = reg();
        for p in ["dotfiles", "plain", "ar"] {
            assert_eq!(
                project_board(&r, p),
                ("ar".into(), "home".into(), "ar".into()),
                "{p}"
            );
        }
        assert_eq!(
            project_board(&r, "nolab"),
            ("nolab".into(), String::new(), "x".into())
        );
        assert_eq!(
            project_board(&r, "ghost"),
            ("ghost".into(), String::new(), String::new())
        );
    }

    #[test]
    fn a_rows_words_drop_markers_and_tags_and_its_brief_drops_its_own_first_line() {
        assert_eq!(
            bare_words("fix <!-- x --> #size/m  thing #high"),
            "fix thing"
        );
        assert_eq!(bare_words("a#b #c"), "a#b");
        assert_eq!(bare_words("#a #b\n x  y "), "\nx y");
        assert_eq!(row_brief("Do X", "Do X #tag\nmore\n"), "more");
        assert_eq!(row_brief("Other", "Do X\nmore"), "Do X\nmore");
        assert_eq!(row_brief("Do X", "Do X"), "");
        assert_eq!(row_brief("w", "a <!-- b -->c\nd <!-- open"), "a c\nd ");
        assert_eq!(row_brief("w", "x --> y"), " y");
    }
}
