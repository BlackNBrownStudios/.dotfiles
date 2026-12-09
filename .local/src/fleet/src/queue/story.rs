//! An add's story row: the board row an item closes when it lands, filed, linked or looked up
//! through `notes ptask` (the rows' one writer). `agent-queue store` reaches it through storyops;
//! the bash entry of an add (lib/add.sh) calls those ops until cmd_add is native.
//!
//! Every function reads and writes `notes` through the [`Notes`] trait, so a test answers it with
//! a fake and no program runs. A function says what it prints (`out`, the lines a caller reads)
//! and what it warns of (`err`) in a [`Said`]; none stops an add: the bash functions returned 0
//! on every path that files nothing, and a refusal is an `Err` carrying `die`'s message.

use super::board::NOTES;
use super::owners::Item;
use super::{hold, store, writers};
use crate::json::{self, Value};
use agent_core::priority;
use project_map::Registry;
use std::path::Path;
use std::process::{Command, Stdio};

/// What a call prints for its caller and what it warns of on stderr, a line each.
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    pub out: Vec<String>,
    pub err: Vec<String>,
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
            let Ok(mut child) = crate::spawn(&mut cmd) else {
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
        let spawned = crate::spawn(&mut cmd);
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

    fn gate(&self, row: &str, prof: &str, lane: &str, tags: &[String]) -> (String, bool) {
        writers::gate_row(row, prof, lane, tags)
    }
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
fn last_line(s: &str) -> &str {
    s.rsplit('\n').next().unwrap_or(s)
}

fn call(n: &dyn Notes, prof: &str, args: &[&str]) -> (i32, String) {
    n.call(prof, args, &Extra::default())
}

fn merged(n: &dyn Notes, prof: &str, args: &[&str]) -> (i32, String) {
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
fn cut_markers(line: &str) -> String {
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

/// One line without markers or `#tag`s, its spaces squeezed and its ends trimmed: the sed of bare_words.
fn bare_line(line: &str) -> String {
    let s = cut_markers(line);
    let chars: Vec<char> = s.chars().collect();
    let tag_char = |c: char| c.is_ascii_alphanumeric() || "_/:.-".contains(c);
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let hash = if i == 0 && chars[0] == '#' {
            Some(0)
        } else if chars[i] == ' ' && chars.get(i + 1) == Some(&'#') {
            Some(i + 1)
        } else {
            None
        };
        if let Some(h) = hash.filter(|h| chars.get(h + 1).is_some_and(char::is_ascii_alphabetic)) {
            i = h + 2;
            while i < chars.len() && tag_char(chars[i]) {
                i += 1;
            }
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

fn triple(a: &str, b: &str, c: &str) -> String {
    format!("{a}\t{b}\t{c}")
}

/// The open or started row `id` of `project` in a `notes board --json --id` feed.
fn feed_row(feed: &str, project: &str, id: &str) -> Option<Value> {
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
fn board_feed(n: &dyn Notes, id: &str) -> Option<String> {
    let (rc, out) = call(n, "", &["board", "--json", "--id", id]);
    (rc == 0 && !out.is_empty()).then_some(out)
}

/// epic_tag: whether a row may be tagged `#of/<epic>`: the epic's code is the board's, or the board's own
/// sheet holds it open (ar-4938 sits on the home-config sheet, so its verify row got no #of/).
pub fn epic_tag(n: &dyn Notes, epic: &str, code: &str, lab: &str, project: &str) -> bool {
    if epic.is_empty() {
        return false;
    }
    if epic.rsplit_once('-').map_or(epic, |(c, _)| c) == code {
        return true;
    }
    let (_, out) = call(n, lab, &["ptask", project, "epics"]);
    out.contains(&format!("id:{epic} "))
}

/// story_overlap: the live item notes reported the new row is like (`overlaps <slug> (...)`, ar-7421).
fn story_overlap(out: &str) -> Option<String> {
    out.lines().find_map(|l| {
        let rest = l.strip_prefix("overlaps ")?;
        let (slug, _) = rest.split_once(' ')?;
        Some(slug.to_string())
    })
}

// ---------------------------------------------------------------------------------------------
// Filing a row

/// What file_story is given: the add's values, each as the bash arguments and environment held it.
#[derive(Default)]
pub struct Filing<'a> {
    pub project: &'a str,
    pub title: &'a str,
    pub priority: &'a str,
    pub epic: &'a str,
    /// The channel of a human's want, or empty.
    pub want: &'a str,
    pub body: &'a str,
    /// Non-empty files the row un-started (an add the queue does not take).
    pub keep: &'a str,
    /// Board gate tags, space-separated, no `#`.
    pub gates: &'a str,
    /// The item's tags.
    pub tags: &'a str,
    pub item: &'a str,
    /// AQ_ITEM_PLAN, AQ_ITEM_TAKES, AQ_STORY_WHY.
    pub plan: &'a str,
    pub takes: &'a str,
    pub why: &'a str,
    /// AQ_STORY_OWED, AQ_ADD_REPEAT, AQ_OVERLAP_OUT and caller_in_session as set.
    pub owed: bool,
    pub repeat: bool,
    pub overlap_out: bool,
    pub in_session: bool,
}

/// Whether a row's item goes through a locked sprint's interrupt lane.
fn interrupt_tag(tags: &str) -> bool {
    let t = format!(" {tags} ");
    t.contains(" interrupt ") || t.contains(" #interrupt ")
}

/// A gate or tag a hashtag can carry: `^[A-Za-z0-9][A-Za-z0-9_/-]*$`.
fn hashtag(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && cs.all(|c| c.is_ascii_alphanumeric() || "_/-".contains(c))
}

/// `^[a-z0-9]+-[0-9]+$`
fn row_id_shaped(s: &str) -> bool {
    s.split_once('-').is_some_and(|(a, b)| {
        !a.is_empty()
            && !b.is_empty()
            && a.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && b.bytes().all(|c| c.is_ascii_digit())
    })
}

/// The rows a phase takes that are open on the board, each with its project, in the order the phase lists them.
fn open_takes(n: &dyn Notes, takes: &[&str]) -> Vec<(String, String)> {
    let (rc, out) = call(n, "", &["board", "--json"]);
    let Some(feed) = Some(out)
        .filter(|o| rc == 0 && !o.is_empty())
        .and_then(|o| json::parse(&o))
    else {
        return Vec::new();
    };
    takes
        .iter()
        .filter(|id| row_id_shaped(id))
        .filter_map(|id| {
            let r = feed.at("rows").items().iter().find(|r| {
                r.at("id").as_str() == Some(id) && r.at("state").as_str() == Some("open")
            })?;
            Some((id.to_string(), r.at("project").text()))
        })
        .collect()
}

/// The first taken row a phase runs on and the others it makes wait: what `take_rows` found.
struct Taken {
    take: (String, String, String),
    rest: Vec<(String, String, String)>,
}

/// A phase that takes rows runs on the first open one no live item runs (ar-6672); each other open
/// taken row waits on it. `owned` says whether a live item already works `<board>:<id>`, or `Err` when
/// the queue could not be read: no row is then taken or filed, since an owner that cannot be seen is
/// not a free row.
fn take_rows(
    n: &dyn Notes,
    reg: &Registry,
    owned: &dyn Fn(&str) -> Result<bool, ()>,
    takes: &[&str],
) -> Result<Option<Taken>, ()> {
    let mut take = None;
    let mut rest = Vec::new();
    for (r, tp) in open_takes(n, takes) {
        let (rp, rl, _) = project_board(reg, &tp);
        if rl.is_empty() || owned(&format!("{rp}:{r}"))? {
            continue;
        }
        if take.is_none() {
            take = Some((rp, rl, r));
        } else {
            rest.push((rp, rl, r));
        }
    }
    Ok(take.map(|take| Taken { take, rest }))
}

/// file_story: the row the item closes on merge, as `<board>\t<profile>\t<id>` in `out`, else nothing
/// (a failed write never stops the add), or `gated` (the intake gate or daily cap refused the row), or
/// `intake` / `inbox` (the row went to the outbox: notes' one intake path, exit 4). With
/// `overlap_out`, `overlaps\t<slug>` comes first when notes names a live item the row is like.
pub fn file_story(
    n: &dyn Notes,
    reg: &Registry,
    owned: &dyn Fn(&str) -> Result<bool, ()>,
    f: &Filing,
) -> Said {
    let mut said = Said::default();
    let (project, lab, code) = project_board(reg, f.project);
    if lab.is_empty() || code.is_empty() {
        return said;
    }
    if !n.present() {
        said.err
            .push("agent-queue: no story row filed: no notes on PATH".into());
        return said;
    }
    let mut gates = f.gates.to_string();
    if interrupt_tag(f.tags) {
        if !gates.is_empty() {
            gates.push(' ');
        }
        gates.push_str("interrupt");
    }
    let gate_tags: Vec<String> = gates.split_whitespace().map(String::from).collect();
    let gt: String = gate_tags.iter().map(|g| format!(" #{g}")).collect();
    let keep = !f.keep.is_empty();
    let prio_tag = if f.priority.is_empty() {
        String::new()
    } else {
        format!(" #{}", f.priority)
    };
    let mut origin = None;
    if !f.want.is_empty() {
    } else if !f.plan.is_empty() {
        origin = Some("plan");
    } else if !keep && f.owed {
        origin = Some("agent-queue");
    }

    let takes: Vec<&str> = f.takes.split_whitespace().collect();
    if !takes.is_empty() {
        let Ok(found) = take_rows(n, reg, owned, &takes) else {
            said.err.push(
                "agent-queue: no story row filed: could not check which of the taken rows a live item works"
                    .into(),
            );
            return said;
        };
        if let Some(t) = found {
            let (tproj, tlab, take) = &t.take;
            if !gate_tags.is_empty() {
                let (hint, ok) = n.gate(&format!("{tproj}:{take}"), tlab, "agent", &gate_tags);
                if !ok {
                    said.err.push(format!(
                        "agent-queue: taken row {take} did not take its gates ({gates}); add them by hand: {hint}"
                    ));
                    return said;
                }
            }
            if !keep && call(n, tlab, &["ptask", tproj, "--agent", "start", take]).0 != 0 {
                said.err.push(format!(
                    "agent-queue: taken row {take} on {tproj} could not be started"
                ));
            }
            for (rp, rl, r) in &t.rest {
                let (hint, ok) = n.gate(
                    &format!("{rp}:{r}"),
                    rl,
                    "agent",
                    &[format!("after/{take}")],
                );
                if !ok {
                    said.err.push(format!(
                        "agent-queue: taken row {r} on {rp} did not take #after/{take}, so dispatch may pick it beside the phase: {hint}"
                    ));
                }
            }
            said.out.push(triple(tproj, tlab, take));
            return said;
        }
    }

    let of = if epic_tag(n, f.epic, &code, &lab, &project) {
        format!(" #of/{}", f.epic)
    } else {
        String::new()
    };
    // The row's words: no markers or #tags of the task's own, cut to the board's 80 by `notes`.
    let text = bare_words(f.title);
    if text.is_empty() {
        return said;
    }
    let (rc, row) = merged(
        n,
        &lab,
        &["ptask", &project, "--agent", "propose", "--", &text],
    );
    if rc != 0 {
        said.err.push(format!(
            "agent-queue: no story row filed on {project}: {}",
            last_line(&row)
        ));
        return said;
    }
    let brief = row_brief(&row, f.body).trim_end_matches('\n').to_string();
    let mut args: Vec<String> = ["ptask", &project, "--agent", "add"]
        .map(String::from)
        .to_vec();
    if !brief.is_empty() {
        args.push(format!("--detail={brief}"));
    }
    if !f.item.is_empty() {
        args.push(format!("--detail=item: {}", f.item));
    }
    if !f.want.is_empty() {
        args.extend(["--want".into(), f.want.into()]);
    }
    if let Some(o) = origin {
        args.extend(["--origin".into(), o.into()]);
    }
    if !f.why.is_empty() {
        args.extend(["--why".into(), f.why.into()]);
    }
    args.extend(["--".into(), format!("{row}{prio_tag}{of}{gt}")]);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let (rc, out) = n.call(
        &lab,
        &argv,
        &Extra {
            env: vec![("AQ_OVERLAP_SELF", f.item), ("AQ_OVERLAP_PLAN", f.plan)],
            merged: true,
            ..Extra::default()
        },
    );
    let (_, ids) = n.call(
        "",
        &["row", "id"],
        &Extra {
            stdin: Some(&format!("{out}\n")),
            ..Extra::default()
        },
    );
    let id = ids.split('\n').next().unwrap_or_default().to_string();
    if f.overlap_out {
        if let Some(slug) = story_overlap(&out) {
            said.out.push(format!("overlaps\t{slug}"));
        }
    }
    let why_not = |said: &mut Said, tail: &str| {
        said.err.push(format!(
            "agent-queue: no story row filed on {project}: {tail}"
        ));
    };
    match rc {
        4 => {
            if keep {
                said.out.push("inbox".into());
                return said;
            }
            why_not(
                &mut said,
                if f.want.is_empty() {
                    "new work from a session or runner goes to the outbox for triage, so the item has no row"
                } else {
                    "a session's want goes to the outbox for triage, so the item has no row"
                },
            );
            said.out.push("intake".into());
            return said;
        }
        0 => {
            if id.is_empty() {
                said.err.push(format!(
                    "agent-queue: story row on {project} has no id, not linked: {}",
                    last_line(&out)
                ));
                return said;
            }
            if !keep && call(n, &lab, &["ptask", &project, "--agent", "start", &id]).0 != 0 {
                said.err.push(format!(
                    "agent-queue: story row {id} on {project} could not be started"
                ));
            }
        }
        3 => {
            if id.is_empty() {
                said.err.push(format!(
                    "agent-queue: no story row filed: {}",
                    last_line(&out)
                ));
                return said;
            }
            // The twin is open: start it unless a live item already did, or the row is left on the board.
            let untouched = out.contains(": - [ ] ");
            if !keep && untouched {
                call(n, &lab, &["ptask", &project, "--agent", "start", &id]);
            }
            if !gate_tags.is_empty() {
                let (hint, ok) = n.gate(&format!("{project}:{id}"), &lab, "agent", &gate_tags);
                if !ok {
                    said.err.push(format!(
                        "agent-queue: the open row {id} on {project} did not take its gates, so nothing was filed: {hint}"
                    ));
                    return said;
                }
            }
            // A --repeat add is new work under its slug, so a twin no item had started takes the add's
            // brief, priority and tags (ar-5138); a session's add leaves the twin as it is (ar-2943).
            if f.repeat && untouched && !f.in_session {
                if !brief.is_empty()
                    && call(
                        n,
                        &lab,
                        &[
                            "ptask",
                            &project,
                            "--agent",
                            "edit",
                            &id,
                            &format!("--brief={brief}"),
                        ],
                    )
                    .0 != 0
                {
                    said.err.push(format!(
                        "agent-queue: the open row {id} on {project} kept its old brief: rewrite it with notes --profile {lab} ptask {project} --agent edit {id} --brief=<the task>"
                    ));
                }
                let mut rt: Vec<String> = Some(f.priority)
                    .filter(|p| !p.is_empty())
                    .map(String::from)
                    .into_iter()
                    .collect();
                for g in f.tags.split_whitespace() {
                    let g = g.strip_prefix('#').unwrap_or(g);
                    if hashtag(g) {
                        rt.push(g.to_string());
                    }
                }
                if !rt.is_empty() {
                    let (hint, ok) = n.gate(&format!("{project}:{id}"), &lab, "agent", &rt);
                    if !ok {
                        said.err.push(format!(
                            "agent-queue: the open row {id} on {project} kept its old priority and tags: {hint}"
                        ));
                    }
                }
            }
        }
        6 => {
            // The intake gate or the daily cap (notes EXIT_GATED): nothing was written.
            why_not(&mut said, last_line(&out));
            said.out.push("gated".into());
            return said;
        }
        _ => {
            why_not(&mut said, last_line(&out));
            return said;
        }
    }
    said.out.push(triple(&project, &lab, &id));
    said
}

// ---------------------------------------------------------------------------------------------
// Linking a row already filed

/// link_row: an open row of the project's agent board, started now, for an item that works a row already
/// filed: `<board>\t<profile>\t<id>`, or the refusal as `die` said it. `owner` is the slug of a live item that
/// already works `<board>:<id>`, or `Err` when the queue could not be read.
pub fn link_row(
    n: &dyn Notes,
    reg: &Registry,
    map: &str,
    owner: &dyn Fn(&str) -> Result<Option<String>, ()>,
    id: &str,
    project: &str,
) -> Result<String, String> {
    let (project, lab, code) = project_board(reg, project);
    if lab.is_empty() || code.is_empty() {
        return Err(format!(
            "--row {id}: {project} has no agent board (no lab or code in {map}, nor a board key naming one)"
        ));
    }
    match owner(&format!("{project}:{id}")) {
        Err(()) => {
            return Err(format!(
                "--row {id}: could not check the queue for an item on that row"
            ))
        }
        Ok(Some(taken)) => {
            return Err(format!(
                "--row {id}: {taken} already works that row; to take it over: agent-queue claim {taken}"
            ))
        }
        Ok(None) => {}
    }
    if !n.present() {
        return Err(format!("--row {id}: no notes on PATH"));
    }
    let (rc, out) = merged(n, &lab, &["ptask", &project, "--agent", "start", id]);
    if rc != 0 {
        return Err(format!(
            "--row {id}: not an open row on the {project} agent board: {}",
            last_line(&out)
        ));
    }
    Ok(triple(&project, &lab, id))
}

/// prior_story: the row this slug's last item recorded, when that row is still open on this project's board
/// (started now if it was not): `<board>\t<profile>\t<id>`. A re-queue keeps its row by its id, not its words.
pub fn prior_story(
    n: &dyn Notes,
    reg: &Registry,
    dir: &Path,
    slug: &str,
    project: &str,
) -> Option<String> {
    let f = store::latest_done(dir, slug)?;
    let f = f.to_str()?;
    let row = hold::item_row(f);
    let prof = hold::head(f, "profile");
    let (board, _, _) = project_board(reg, project);
    let key = row.split_once(':').map_or(row.as_str(), |(_, k)| k);
    let from = row.split_once(':').map_or(row.as_str(), |(b, _)| b);
    if from != board || prof.is_empty() || !n.present() {
        return None;
    }
    (call(n, &prof, &["ptask", &board, "--agent", "start", key]).0 == 0)
        .then(|| triple(&board, &prof, key))
}

/// brief_to_row: an item linked to a row already filed carries its task onto it: each line of its brief the
/// row's details lack goes on as a detail line, after the row's own (ar-3159). Warns, never stops.
pub fn brief_to_row(n: &dyn Notes, project: &str, prof: &str, id: &str, task: &str) -> Said {
    let mut said = Said::default();
    let Some(row) = board_feed(n, id).and_then(|f| feed_row(&f, project, id)) else {
        said.err.push(format!(
            "agent-queue: row {id} on {project} was not read, so the item's task is not on it"
        ));
        return said;
    };
    let brief = row_brief(&row.at("text").text(), task);
    let details: Vec<&str> = row
        .at("details")
        .items()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let add: Vec<String> = brief
        .trim_end_matches('\n')
        .split('\n')
        .filter(|l| !l.trim().is_empty() && !details.contains(l))
        .map(|l| format!("--detail={l}"))
        .collect();
    if add.is_empty() {
        return said;
    }
    let mut args = vec!["ptask", project, "--agent", "edit", id];
    args.extend(add.iter().map(String::as_str));
    let (rc, out) = merged(n, prof, &args);
    if rc != 0 {
        said.err.push(format!(
            "agent-queue: row {id} on {project} did not take the item's task: {}",
            last_line(&out)
        ));
    }
    said
}

// ---------------------------------------------------------------------------------------------
// Priority

/// board_row_priority: the open row's priority as the feed reads it, or `default` when notes cannot say.
pub fn board_row_priority(n: &dyn Notes, project: &str, id: &str, default: &str) -> String {
    board_feed(n, id)
        .and_then(|f| feed_row(&f, project, id))
        .and_then(|r| r.at("priority").as_str().map(String::from))
        .filter(|p| priority::is_word(p))
        .unwrap_or_else(|| default.to_string())
}

/// row_prio_write: put the item's new priority on its board row through notes, so the row the queue order
/// reads says it too. An item with no row has only its own line; a failed write names the command to run.
pub fn row_prio_write(n: &dyn Notes, file: &str, prio: &str) -> Option<String> {
    let row = hold::item_row(file);
    if row.is_empty() {
        return None;
    }
    let (hint, ok) = n.gate(
        &row,
        &hold::head(file, "profile"),
        &hold::head(file, "lane"),
        &[prio.to_string()],
    );
    (!ok).then(|| {
        format!(
            "agent-queue: board row {} still has its old priority, which the queue order reads: {hint}",
            row.split_once(':').map_or(row.as_str(), |(_, k)| k)
        )
    })
}

/// row_prios: `{"<board>:<id>": priority}` of each open board row an item in `states` (done aside) works,
/// one board read of those rows only (the whole board was past the kernel's argument limit), or none
/// when no item works a row or notes cannot answer. An untagged row reads as the feed gives it.
pub fn row_prios(n: &dyn Notes, dir: &Path, states: &[&str]) -> Option<String> {
    let mut keys: Vec<String> = Vec::new();
    for st in states
        .iter()
        .filter(|s| matches!(**s, "queued" | "running" | "waiting" | "review"))
    {
        for f in store::items_in(&dir.join(st)) {
            let Ok(text) = std::fs::read(&f) else {
                continue;
            };
            let text = String::from_utf8_lossy(&text);
            for line in text.split('\n') {
                if line == "---" {
                    break;
                }
                let Some(v) = line
                    .strip_prefix("row:")
                    .or_else(|| line.strip_prefix("from:"))
                else {
                    continue;
                };
                let v = v.trim_start_matches(' ');
                let v = v.strip_prefix("board:").unwrap_or(v);
                let v = v.trim_end_matches([' ', '\t', '\r']);
                if v.contains(':') {
                    keys.push(v.to_string());
                }
            }
        }
    }
    keys.sort();
    keys.dedup();
    if keys.is_empty() {
        return None;
    }
    let mut ids: Vec<&str> = Vec::new();
    for k in &keys {
        let id = k.rsplit(':').next().unwrap_or_default();
        if !id.is_empty() && !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return None;
    }
    let mut args = vec!["board", "--json"];
    for id in &ids {
        args.extend(["--id", id]);
    }
    let (rc, out) = call(n, "", &args);
    if rc != 0 {
        return None;
    }
    let feed = json::parse(&out)?;
    let mut found: Vec<(String, String)> = Vec::new();
    for r in feed.at("rows").items() {
        let (Some(project), Some(id)) = (r.at("project").as_str(), r.at("id").as_str()) else {
            continue;
        };
        let key = format!("{project}:{id}");
        let open = matches!(r.at("state").as_str(), Some("open" | "doing"));
        let Some(p) = r.at("priority").as_str().filter(|p| priority::is_word(p)) else {
            continue;
        };
        if !open || !keys.contains(&key) {
            continue;
        }
        match found.iter_mut().find(|(k, _)| *k == key) {
            Some(e) => e.1 = p.to_string(),
            None => found.push((key, p.to_string())),
        }
    }
    Some(format!(
        "{{{}}}",
        found
            .iter()
            .map(|(k, v)| format!("{}:{}", json::quote(k), json::quote(v)))
            .collect::<Vec<_>>()
            .join(",")
    ))
}

// ---------------------------------------------------------------------------------------------
// Rows a task names

/// The row ids a text names: `<2-4 letters>-<digits>` not glued to a longer word, lower case, each once,
/// the first eight.
fn named_ids(text: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let cs: Vec<char> = line.chars().collect();
        // `pos` is where the last match ended: a boundary character is consumed with its id, so the
        // next id starts after `pos` unless it opens the line.
        let (mut pos, mut s) = (0, 0);
        while s <= cs.len() {
            let valid =
                s == 0 || (s > pos && !cs[s - 1].is_ascii_alphanumeric() && cs[s - 1] != '-');
            let mut j = s;
            while valid && j < cs.len() && cs[j].is_ascii_alphabetic() {
                j += 1;
            }
            let mut k = j + 1;
            if valid
                && (2..=4).contains(&(j - s))
                && cs.get(j) == Some(&'-')
                && cs.get(k).is_some_and(char::is_ascii_digit)
            {
                while k < cs.len() && cs[k].is_ascii_digit() {
                    k += 1;
                }
                let id: String = cs[s..k].iter().collect::<String>().to_ascii_lowercase();
                if !ids.contains(&id) {
                    ids.push(id);
                }
                (pos, s) = (k, k);
                continue;
            }
            s += 1;
        }
    }
    ids.truncate(8);
    ids
}

/// What takes_warn is told: the add's own values.
#[derive(Default)]
pub struct Names<'a> {
    pub plan: &'a str,
    pub from: &'a str,
    pub title: &'a str,
    pub text: &'a str,
    pub story_row: &'a str,
    pub row: &'a str,
    pub epic: &'a str,
    pub takes: &'a str,
}

/// takes_warn: an add that names an open board row in its title or task, and links it neither as its row nor in
/// `takes:`, says so: its landing would not close that row (ar-6921). Only an add by a human or a session.
pub fn takes_warn(n: &dyn Notes, a: &Names) -> Vec<String> {
    if !a.plan.is_empty() || !n.present() {
        return Vec::new();
    }
    let by_hand = a.from == "human"
        || a.from == "session"
        || a.from.starts_with("item:")
        || a.from.starts_with("ask:");
    if !by_hand {
        return Vec::new();
    }
    let ids = named_ids(&format!("{}\n{}\n", a.title, a.text));
    if ids.is_empty() {
        return Vec::new();
    }
    let (rc, out) = call(n, "", &["board", "--json"]);
    let Some(feed) = Some(out)
        .filter(|o| rc == 0 && !o.is_empty())
        .and_then(|o| json::parse(&o))
    else {
        return Vec::new();
    };
    let taken: Vec<&str> = a
        .takes
        .split_whitespace()
        .map(|w| w.rsplit(':').next().unwrap_or(w))
        .collect();
    ids.iter()
        .filter(|id| {
            ![a.story_row, a.row, a.epic].contains(&id.as_str()) && !taken.contains(&id.as_str())
        })
        .filter(|id| {
            feed.at("rows")
                .items()
                .iter()
                .any(|r| r.at("id").as_str() == Some(id) && r.at("state").as_str() == Some("open"))
        })
        .map(|id| {
            format!(
                "agent-queue: task names open row {id}; pass --takes {id} if this work closes it"
            )
        })
        .collect()
}

/// The slug of the first live item that works `board:id`, as live_owner's first line named it.
pub fn row_owner(items: &[Item], row: &str, own_plan: &str) -> Result<Option<String>, String> {
    let q = super::owners::Ask {
        kind: "row",
        value: row,
        me: "",
        own_plan,
    };
    Ok(super::owners::owners(items, &q)?
        .first()
        .map(|i| i.slug.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::writers::fixture::{done, item, world};
    use crate::test_util::Scratch;
    use std::cell::RefCell;

    /// A notes that records each call as `<profile>|<args>` and answers the first rule whose text the
    /// call holds, else `0` and nothing.
    struct Fake {
        calls: RefCell<Vec<String>>,
        rules: Vec<(&'static str, i32, String)>,
        gate_ok: bool,
        gated: RefCell<Vec<String>>,
    }

    impl Fake {
        fn new(rules: &[(&'static str, i32, &str)]) -> Fake {
            Fake {
                calls: RefCell::new(Vec::new()),
                rules: rules
                    .iter()
                    .map(|(k, rc, o)| (*k, *rc, o.to_string()))
                    .collect(),
                gate_ok: true,
                gated: RefCell::new(Vec::new()),
            }
        }
        fn saw(&self, what: &str) -> bool {
            self.calls.borrow().iter().any(|c| c.contains(what))
        }
        fn count(&self, what: &str) -> usize {
            self.calls
                .borrow()
                .iter()
                .filter(|c| c.contains(what))
                .count()
        }
    }

    impl Notes for Fake {
        fn present(&self) -> bool {
            true
        }
        fn call(&self, prof: &str, args: &[&str], x: &Extra) -> (i32, String) {
            let line = format!("{prof}|{}", args.join(" "));
            self.calls.borrow_mut().push(line.clone());
            if let Some(s) = x.stdin {
                self.calls.borrow_mut().push(format!("stdin {s}"));
            }
            for (k, v) in &x.env {
                self.calls.borrow_mut().push(format!("env {k}={v}"));
            }
            // `row id` reads the add's output: the id is its `row:` line.
            if args == ["row", "id"] {
                let id = x
                    .stdin
                    .unwrap_or("")
                    .lines()
                    .find_map(|l| l.strip_prefix("row "))
                    .unwrap_or("");
                return (0, id.to_string());
            }
            self.rules
                .iter()
                .find(|(k, _, _)| line.contains(k))
                .map_or((0, String::new()), |(_, rc, o)| (*rc, o.clone()))
        }
        fn gate(&self, row: &str, prof: &str, lane: &str, tags: &[String]) -> (String, bool) {
            self.gated
                .borrow_mut()
                .push(format!("{row} {prof} {lane} {}", tags.join(",")));
            (format!("notes ptask tag {row}"), self.gate_ok)
        }
    }

    const MAP: &str = r#"{"trackers":{
        "ar":{"lab":"home","code":"ar"},
        "dotfiles":{"owner":"ar"},
        "plain":{"board":"ar"},
        "nolab":{"code":"x"}}}"#;

    fn reg() -> Registry {
        Registry::parse(MAP).unwrap()
    }

    fn filing<'a>() -> Filing<'a> {
        Filing {
            project: "dotfiles",
            title: "Fix the thing #size/m",
            priority: "high",
            body: "Fix the thing\nmore words",
            item: "fix-thing",
            ..Filing::default()
        }
    }

    fn free(_: &str) -> Result<bool, ()> {
        Ok(false)
    }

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

    #[test]
    fn a_filed_row_is_proposed_added_and_started() {
        let n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--agent add", 0, "row ar-9\nfiled"),
        ]);
        let said = file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                gates: "after/ar-1",
                tags: "interrupt",
                ..filing()
            },
        );
        assert_eq!(said.out, ["ar\thome\tar-9"]);
        assert!(said.err.is_empty(), "{:?}", said.err);
        assert!(n.saw("home|ptask ar --agent propose -- Fix the thing"));
        assert!(
            n.saw("-- Fix the thing #high #after/ar-1 #interrupt"),
            "{:?}",
            n.calls
        );
        assert!(n.saw("--detail=item: fix-thing"));
        assert!(n.saw("env AQ_OVERLAP_SELF=fix-thing"));
        assert!(n.saw("home|ptask ar --agent start ar-9"));
        assert!(!n.saw("--origin"), "no plan, no owed work: no origin");
    }

    #[test]
    fn who_files_a_row_names_its_origin_and_a_want_names_the_channel() {
        let add = |f: &Filing| {
            let n = Fake::new(&[("--agent add", 0, "row ar-9")]);
            file_story(&n, &reg(), &free, f);
            n
        };
        assert!(add(&Filing {
            plan: "p.md",
            ..filing()
        })
        .saw("--origin plan"));
        assert!(add(&Filing {
            owed: true,
            ..filing()
        })
        .saw("--origin agent-queue"));
        assert!(!add(&Filing {
            owed: true,
            keep: "keep",
            ..filing()
        })
        .saw("--origin"));
        let w = add(&Filing {
            want: "chat",
            plan: "p.md",
            owed: true,
            ..filing()
        });
        assert!(w.saw("--want chat") && !w.saw("--origin"));
        assert!(add(&Filing {
            why: "because",
            ..filing()
        })
        .saw("--why because"));
        assert!(
            !add(&Filing {
                keep: "1",
                ..filing()
            })
            .saw("--agent start"),
            "a kept row is not started"
        );
    }

    #[test]
    fn a_row_with_no_board_no_words_or_no_notes_files_nothing() {
        let n = Fake::new(&[]);
        assert_eq!(
            file_story(
                &n,
                &reg(),
                &free,
                &Filing {
                    project: "nolab",
                    ..filing()
                }
            ),
            Said::default()
        );
        assert_eq!(
            file_story(
                &n,
                &reg(),
                &free,
                &Filing {
                    title: "#only #tags",
                    ..filing()
                }
            ),
            Said::default()
        );
        assert!(n.calls.borrow().is_empty(), "{:?}", n.calls);
    }

    #[test]
    fn a_proposal_notes_refuses_is_said_with_its_last_line() {
        let n = Fake::new(&[("propose", 2, "first\nno good")]);
        let said = file_story(&n, &reg(), &free, &filing());
        assert_eq!(said.err, ["agent-queue: no story row filed on ar: no good"]);
        assert!(said.out.is_empty());
    }

    #[test]
    fn the_outbox_gate_and_cap_exits_print_what_their_caller_reads() {
        let run = |rc: i32, f: &Filing| {
            let n = Fake::new(&[("propose", 0, "t"), ("--agent add", rc, "why\nlast line")]);
            file_story(&n, &reg(), &free, f)
        };
        let s = run(4, &filing());
        assert_eq!(s.out, ["intake"]);
        assert!(s.err[0].ends_with("new work from a session or runner goes to the outbox for triage, so the item has no row"));
        let s = run(
            4,
            &Filing {
                want: "chat",
                ..filing()
            },
        );
        assert!(s.err[0].contains("a session's want goes to the outbox"));
        assert_eq!(
            run(
                4,
                &Filing {
                    keep: "1",
                    ..filing()
                }
            ),
            Said {
                out: vec!["inbox".into()],
                err: vec![]
            }
        );
        let s = run(6, &filing());
        assert_eq!(s.out, ["gated"]);
        assert_eq!(s.err, ["agent-queue: no story row filed on ar: last line"]);
        assert_eq!(
            run(9, &filing()).err,
            ["agent-queue: no story row filed on ar: last line"]
        );
        let s = run(0, &filing());
        assert_eq!(
            s.err,
            ["agent-queue: story row on ar has no id, not linked: last line"]
        );
        assert!(s.out.is_empty());
    }

    #[test]
    fn overlaps_come_before_the_row_when_asked() {
        let n = Fake::new(&[(
            "--agent add",
            0,
            "row ar-9\noverlaps other-item (like ar-2)",
        )]);
        let f = Filing {
            overlap_out: true,
            ..filing()
        };
        assert_eq!(
            file_story(&n, &reg(), &free, &f).out,
            ["overlaps\tother-item", "ar\thome\tar-9"]
        );
        assert_eq!(
            file_story(&n, &reg(), &free, &filing()).out,
            ["ar\thome\tar-9"]
        );
    }

    #[test]
    fn an_open_twin_is_started_gated_and_on_a_repeat_brought_up_to_date() {
        let twin = "row ar-5\nar-5: - [ ] same words";
        let n = Fake::new(&[("propose", 0, "Fix the thing"), ("--agent add", 3, twin)]);
        let f = Filing {
            gates: "hold/x",
            ..filing()
        };
        assert_eq!(file_story(&n, &reg(), &free, &f).out, ["ar\thome\tar-5"]);
        assert!(n.saw("--agent start ar-5"));
        assert_eq!(n.gated.borrow().as_slice(), ["ar:ar-5 home agent hold/x"]);
        assert!(
            !n.saw("--agent edit"),
            "an add that is not a repeat leaves the twin's brief"
        );

        let n = Fake::new(&[("propose", 0, "Fix the thing"), ("--agent add", 3, twin)]);
        let f = Filing {
            repeat: true,
            tags: "docs #cleanup cause:x",
            ..filing()
        };
        file_story(&n, &reg(), &free, &f);
        assert!(n.saw("--agent edit ar-5 --brief=more words"));
        assert_eq!(
            n.gated.borrow().as_slice(),
            ["ar:ar-5 home agent high,docs,cleanup"]
        );

        let n = Fake::new(&[("propose", 0, "Fix the thing"), ("--agent add", 3, twin)]);
        file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                in_session: true,
                ..f
            },
        );
        assert!(
            !n.saw("--agent edit") && n.gated.borrow().is_empty(),
            "a session's add leaves the twin"
        );

        // A twin a live item started stays as it is, and is not started again.
        let n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--agent add", 3, "row ar-5\nar-5: - [/] started"),
        ]);
        let f = Filing {
            repeat: true,
            ..filing()
        };
        assert_eq!(file_story(&n, &reg(), &free, &f).out, ["ar\thome\tar-5"]);
        assert!(!n.saw("--agent start ar-5") && !n.saw("--agent edit"));

        let mut n = Fake::new(&[("propose", 0, "Fix the thing"), ("--agent add", 3, twin)]);
        n.gate_ok = false;
        let s = file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                gates: "hold/x",
                ..filing()
            },
        );
        assert!(s.out.is_empty());
        assert_eq!(s.err, ["agent-queue: the open row ar-5 on ar did not take its gates, so nothing was filed: notes ptask tag ar:ar-5"]);
    }

    #[test]
    fn an_epic_of_the_boards_code_or_one_its_sheet_holds_tags_the_row() {
        let n = Fake::new(&[("ptask ar epics", 0, "id:hc-4 open")]);
        assert!(epic_tag(&n, "ar-12", "ar", "home", "ar"));
        assert!(!n.saw("epics"), "the board's own code needs no read");
        assert!(epic_tag(&n, "hc-4", "ar", "home", "ar"));
        assert!(!epic_tag(&n, "hc-44", "ar", "home", "ar"));
        assert!(!epic_tag(&n, "", "ar", "home", "ar"));
        let n = Fake::new(&[("--agent add", 0, "row ar-9"), ("epics", 0, "id:hc-4 x")]);
        file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                epic: "hc-4",
                ..filing()
            },
        );
        assert!(n.saw("#high #of/hc-4"));
    }

    #[test]
    fn a_phase_that_takes_rows_runs_on_the_first_free_open_one_and_the_rest_wait_on_it() {
        let board = r#"{"rows":[{"id":"ar-3","state":"open","project":"dotfiles"},
            {"id":"ar-4","state":"open","project":"ar"},{"id":"ar-5","state":"open","project":"ar"},
            {"id":"ar-6","state":"done","project":"ar"}]}"#;
        let n = Fake::new(&[("board --json", 0, board)]);
        let busy = |r: &str| Ok(r == "ar:ar-3");
        let f = Filing {
            takes: "ar-3 ar-4 ar-5 ar-6 bad:id",
            gates: "hold/x",
            ..filing()
        };
        let s = file_story(&n, &reg(), &busy, &f);
        assert_eq!(s.out, ["ar\thome\tar-4"], "{:?}", s.err);
        assert!(n.saw("home|ptask ar --agent start ar-4"));
        assert_eq!(
            n.gated.borrow().as_slice(),
            ["ar:ar-4 home agent hold/x", "ar:ar-5 home agent after/ar-4"]
        );
        assert!(
            !n.saw("propose"),
            "a phase files no stand-in for a row it takes"
        );

        // A kept phase leaves the row where it is; nothing open to take files its own row.
        let n = Fake::new(&[("board --json", 0, board)]);
        file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                keep: "1",
                takes: "ar-4",
                ..filing()
            },
        );
        assert!(!n.saw("--agent start"));
        let n = Fake::new(&[("board --json", 0, board), ("--agent add", 0, "row ar-9")]);
        let s = file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                takes: "ar-6",
                ..filing()
            },
        );
        assert_eq!(s.out, ["ar\thome\tar-9"]);

        let mut n = Fake::new(&[("board --json", 0, board)]);
        n.gate_ok = false;
        let s = file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                takes: "ar-4",
                gates: "hold/x",
                ..filing()
            },
        );
        assert!(
            s.out.is_empty()
                && s.err[0]
                    .starts_with("agent-queue: taken row ar-4 did not take its gates (hold/x)")
        );
    }

    #[test]
    fn a_taken_row_whose_owner_cannot_be_seen_is_not_free_and_files_nothing() {
        let board = r#"{"rows":[{"id":"ar-4","state":"open","project":"ar"}]}"#;
        let n = Fake::new(&[("board --json", 0, board)]);
        let blind = |_: &str| Err(());
        let f = Filing {
            takes: "ar-4",
            gates: "hold/x",
            ..filing()
        };
        let s = file_story(&n, &reg(), &blind, &f);
        assert!(s.out.is_empty(), "{:?}", s.out);
        assert_eq!(
            s.err,
            ["agent-queue: no story row filed: could not check which of the taken rows a live item works"]
        );
        assert!(!n.saw("propose") && !n.saw("start") && n.gated.borrow().is_empty());
    }

    #[test]
    fn a_row_is_linked_only_when_open_and_free() {
        let r = reg();
        fn own(o: Option<&'static str>) -> impl Fn(&str) -> Result<Option<String>, ()> {
            move |_: &str| Ok(o.map(String::from))
        }
        let n = Fake::new(&[]);
        assert_eq!(
            link_row(&n, &r, "m.json", &own(None), "ar-7", "dotfiles").unwrap(),
            "ar\thome\tar-7"
        );
        assert!(n.saw("home|ptask ar --agent start ar-7"));
        let e = link_row(&n, &r, "m.json", &own(Some("other")), "ar-7", "dotfiles").unwrap_err();
        assert_eq!(
            e,
            "--row ar-7: other already works that row; to take it over: agent-queue claim other"
        );
        let e = link_row(&n, &r, "m.json", &|_: &str| Err(()), "ar-7", "dotfiles").unwrap_err();
        assert_eq!(
            e,
            "--row ar-7: could not check the queue for an item on that row"
        );
        let e = link_row(&n, &r, "m.json", &own(None), "x-1", "nolab").unwrap_err();
        assert_eq!(e, "--row x-1: nolab has no agent board (no lab or code in m.json, nor a board key naming one)");
        let n = Fake::new(&[("--agent start", 1, "a\nrow is closed")]);
        let e = link_row(&n, &r, "m.json", &own(None), "ar-7", "dotfiles").unwrap_err();
        assert_eq!(
            e,
            "--row ar-7: not an open row on the ar agent board: row is closed"
        );
    }

    #[test]
    fn a_requeue_keeps_the_row_its_last_item_recorded_while_that_row_is_on_the_board() {
        let s = Scratch::new("prior-story");
        let w = world(&s);
        let r = reg();
        let n = Fake::new(&[]);
        assert_eq!(
            prior_story(&n, &r, &w.dir, "x", "dotfiles"),
            None,
            "no done item"
        );
        done(&w, "x", "ok", "row: ar:ar-8\nprofile: home\n");
        assert_eq!(
            prior_story(&n, &r, &w.dir, "x", "dotfiles").unwrap(),
            "ar\thome\tar-8"
        );
        assert!(n.saw("home|ptask ar --agent start ar-8"));
        done(&w, "y", "ok", "from: board:ar:ar-2\nprofile: home\n");
        assert!(
            prior_story(&n, &r, &w.dir, "y", "dotfiles").is_some(),
            "a promoted item's row"
        );
        done(&w, "z", "ok", "row: other:ar-8\nprofile: home\n");
        assert_eq!(
            prior_story(&n, &r, &w.dir, "z", "dotfiles"),
            None,
            "another board's row"
        );
        done(&w, "p", "ok", "row: ar:ar-8\n");
        assert_eq!(
            prior_story(&n, &r, &w.dir, "p", "dotfiles"),
            None,
            "no profile"
        );
        let gone = Fake::new(&[("--agent start", 1, "")]);
        assert_eq!(
            prior_story(&gone, &r, &w.dir, "x", "dotfiles"),
            None,
            "a row notes will not start"
        );
    }

    #[test]
    fn a_linked_item_adds_the_brief_lines_its_row_lacks() {
        let feed = r#"{"rows":[{"id":"ar-7","project":"ar","state":"open","text":"Do X","details":["kept line"]}]}"#;
        let n = Fake::new(&[("board --json --id ar-7", 0, feed)]);
        let s = brief_to_row(
            &n,
            "ar",
            "home",
            "ar-7",
            "Do X\nkept line\n\n  \nnew line\nlast",
        );
        assert!(s.err.is_empty(), "{:?}", s.err);
        assert!(n.saw("home|ptask ar --agent edit ar-7 --detail=new line --detail=last"));
        assert_eq!(n.count("--detail=kept line"), 0);
        let n = Fake::new(&[("board --json --id ar-7", 0, feed)]);
        brief_to_row(&n, "ar", "home", "ar-7", "Do X\nkept line");
        assert!(!n.saw("edit"), "nothing missing, nothing written");
        let n = Fake::new(&[("board --json --id ar-7", 0, feed), ("edit", 2, "no\nbad")]);
        assert_eq!(
            brief_to_row(&n, "ar", "home", "ar-7", "z\nnew").err,
            ["agent-queue: row ar-7 on ar did not take the item's task: bad"]
        );
        let n = Fake::new(&[("board --json --id ar-7", 1, "")]);
        assert_eq!(
            brief_to_row(&n, "ar", "home", "ar-7", "z").err,
            ["agent-queue: row ar-7 on ar was not read, so the item's task is not on it"]
        );
    }

    #[test]
    fn a_rows_priority_is_the_feeds_when_it_is_a_word() {
        let feed = |p: &str| {
            format!(
                r#"{{"rows":[{{"id":"ar-7","project":"ar","state":"doing","priority":"{p}"}}]}}"#
            )
        };
        let n = Fake::new(&[("--id ar-7", 0, &feed("urgent"))]);
        assert_eq!(board_row_priority(&n, "ar", "ar-7", "high"), "urgent");
        let n = Fake::new(&[("--id ar-7", 0, &feed("loud"))]);
        assert_eq!(board_row_priority(&n, "ar", "ar-7", "high"), "high");
        let n = Fake::new(&[("--id ar-7", 1, "")]);
        assert_eq!(board_row_priority(&n, "ar", "ar-7", "high"), "high");
        assert_eq!(board_row_priority(&n, "ar", "ar-8", "low"), "low");
    }

    #[test]
    fn an_items_new_priority_goes_on_its_row_and_a_failure_names_the_command() {
        let s = Scratch::new("prio-write");
        let w = world(&s);
        let with = item(
            &w,
            "queued",
            "a",
            "row: ar:ar-7\nprofile: home\nlane: agent\n",
        );
        let none = item(&w, "queued", "b", "");
        let n = Fake::new(&[]);
        assert_eq!(row_prio_write(&n, &with, "low"), None);
        assert_eq!(n.gated.borrow().as_slice(), ["ar:ar-7 home agent low"]);
        assert_eq!(row_prio_write(&n, &none, "low"), None);
        assert_eq!(n.gated.borrow().len(), 1, "no row, no write");
        let mut n = Fake::new(&[]);
        n.gate_ok = false;
        assert_eq!(
            row_prio_write(&n, &with, "low").unwrap(),
            "agent-queue: board row ar-7 still has its old priority, which the queue order reads: notes ptask tag ar:ar-7"
        );
    }

    #[test]
    fn the_row_priorities_are_one_read_of_the_rows_the_live_items_work() {
        let s = Scratch::new("row-prios");
        let w = world(&s);
        item(&w, "queued", "a", "row: ar:ar-7\n");
        item(&w, "running", "b", "from: board:ar:ar-8\n");
        item(&w, "queued", "c", "row: ar:ar-7\n");
        item(&w, "queued", "d", "row: none\n");
        done(&w, "e", "ok", "row: ar:ar-1\n");
        let feed = r#"{"rows":[
            {"id":"ar-8","project":"ar","state":"open","priority":"low"},
            {"id":"ar-7","project":"ar","state":"doing","priority":"urgent"},
            {"id":"ar-9","project":"ar","state":"open","priority":"high"},
            {"id":"ar-7","project":"other","state":"open","priority":"high"},
            {"id":"ar-6","project":"ar","state":"done","priority":"high"}]}"#;
        let n = Fake::new(&[("board --json", 0, feed)]);
        let got = row_prios(&n, &w.dir, &["queued", "running", "done"]).unwrap();
        assert_eq!(got, r#"{"ar:ar-8":"low","ar:ar-7":"urgent"}"#);
        assert_eq!(
            n.count("|board --json --id ar-7 --id ar-8"),
            1,
            "{:?}",
            n.calls
        );
        assert_eq!(
            row_prios(&n, &w.dir, &["done"]),
            None,
            "done items work no row"
        );
        let down = Fake::new(&[("board", 1, "")]);
        assert_eq!(row_prios(&down, &w.dir, &["queued"]), None);
        let empty = Fake::new(&[("board", 0, r#"{"rows":[]}"#)]);
        assert_eq!(row_prios(&empty, &w.dir, &["queued"]).unwrap(), "{}");
    }

    #[test]
    fn the_rows_a_task_names_are_ids_not_glued_to_a_word() {
        assert_eq!(
            named_ids("see ar-12, UCP-3 and x-9, abcde-4 (ar-12) fooxar-1 -ar-7 ar-5\nhc-77:"),
            ["ar-12", "ucp-3", "ar-5", "hc-77"]
        );
        assert_eq!(named_ids("ar-1 ar-2"), ["ar-1", "ar-2"]);
        assert_eq!(named_ids("(ar-1)"), ["ar-1"]);
        let many: String = (10..30).map(|i| format!("ar-{i} ")).collect();
        assert_eq!(named_ids(&many).len(), 8);
    }

    #[test]
    fn a_task_that_names_an_open_row_it_does_not_take_is_told_so() {
        let feed = r#"{"rows":[{"id":"ar-1","state":"open"},{"id":"ar-2","state":"open"},
            {"id":"ar-3","state":"open"},{"id":"ar-4","state":"open"},{"id":"ar-5","state":"doing"},{"id":"ar-6","state":"done"}]}"#;
        let n = Fake::new(&[("board --json", 0, feed)]);
        let names = Names {
            from: "human",
            title: "ar-1 ar-2 ar-3 ar-4 ar-5 ar-6 ar-7",
            story_row: "ar-1",
            row: "ar-2",
            epic: "ar-3",
            ..Names::default()
        };
        assert_eq!(
            takes_warn(&n, &names),
            ["agent-queue: task names open row ar-4; pass --takes ar-4 if this work closes it"]
        );
        let taken = Names {
            takes: "ar:ar-4",
            ..names
        };
        assert!(takes_warn(&n, &taken).is_empty(), "a taken row is linked");
        let n = Fake::new(&[("board --json", 0, feed)]);
        let by = |from: &'static str, plan: &'static str| {
            takes_warn(
                &n,
                &Names {
                    from,
                    plan,
                    title: "ar-4",
                    ..Names::default()
                },
            )
            .len()
        };
        assert_eq!(
            (by("session", ""), by("item:x", ""), by("ask:x", "")),
            (1, 1, 1)
        );
        assert_eq!(
            (by("auto:x", ""), by("human", "p.md"), by("", "")),
            (0, 0, 0)
        );
        let down = Fake::new(&[("board", 1, "")]);
        assert!(takes_warn(
            &down,
            &Names {
                from: "human",
                title: "ar-4",
                ..Names::default()
            }
        )
        .is_empty());
    }
}
