//! The rows already on a project's sheet and its frozen version notes, as `--file` reads them: one
//! awk-like pass over the files, the titles through `notes row parse`, and the reads over them
//! (`twins`, `held`, a row's brief).

use super::{die, R};
use std::process::{Command, Stdio};

/// One task row on the project's sheet or its frozen version notes.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Row {
    /// `open`, or `closed` for a ticked row, done or dropped.
    pub state: String,
    /// The title as `notes row parse` reads it.
    pub title: String,
    /// The row's owner (`row_tags::owner`), as `notes board --json` reads it.
    pub lane: String,
    pub id: String,
    /// `todo`, `doing` (`[/]`) or `done`.
    pub mark: String,
    /// How a ticked row closed: `dup:<id>`, `dropped`, `met` (closed with this check's own PASS
    /// proof) or `done`.
    pub close: String,
    /// Whether it has child rows (indented under it, or naming it in `#of/`).
    pub kids: bool,
    /// Its `#urgent`, `#high`, `#normal` or `#low`.
    pub prio: String,
    /// The rest of its `from project-stage-check <name> --file` detail line, which a reworded row keeps.
    pub from: String,
    /// The titles of its `was:` lines (the words it was reworded or joined from), joined by \x1e.
    pub was: String,
}

/// A row as the awk pass reads it, before its title and lane.
pub(super) struct RawRow {
    pub row: Row,
    pub agent_file: bool,
    pub text: String,
    pub was: Vec<String>,
}

/// `^[ \t]*- \[.\] `: the indent of a task row line.
pub(super) fn task_indent(line: &str) -> Option<usize> {
    let ind = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[ind..];
    let r = rest.strip_prefix("- [")?;
    let mut ch = r.chars();
    ch.next()?;
    ch.as_str().starts_with("] ").then_some(ind)
}

/// The rows of these files, as sheet_rows' awk read them: `files` are `(path, text)`, and a row in
/// a file under `agent_dir` is on the agent's lane unless its tag says otherwise.
pub(super) fn raw_rows(files: &[(String, String)], agent_dir: &str) -> Vec<RawRow> {
    let mut out: Vec<RawRow> = Vec::new();
    for (path, text) in files {
        let agent_file = path.starts_with(agent_dir);
        // The open rows above this line, (indent, index), and the row a detail line belongs to.
        let mut stack: Vec<(usize, usize)> = Vec::new();
        let mut cur: Option<usize> = None;
        for line in text.lines() {
            if let Some(ind) = task_indent(line) {
                while stack.last().is_some_and(|(i, _)| *i >= ind) {
                    stack.pop();
                }
                if let Some((_, k)) = stack.last() {
                    out[*k].row.kids = true;
                }
                stack.push((ind, out.len()));
                cur = Some(out.len());
                out.push(task_row(line, ind, agent_file));
                continue;
            }
            if cur.is_some_and(|k| detail(&mut out[k], line)) {
                continue;
            }
            if line.starts_with(|c: char| c != ' ' && c != '\t') {
                cur = None;
                stack.clear();
            }
        }
    }
    let of: Vec<String> = out.iter().flat_map(|r| of_ids(&r.text)).collect();
    for r in &mut out {
        if of.contains(&r.row.id) {
            r.row.kids = true;
        }
    }
    out
}

/// One task row line, its box at `ind`.
fn task_row(line: &str, ind: usize, agent_file: bool) -> RawRow {
    let mark = match line[ind + 3..].chars().next().unwrap_or(' ') {
        '/' => "doing",
        'x' | 'X' => "done",
        _ => "todo",
    };
    let close = if mark != "done" {
        "-".to_string()
    } else if let Some(d) = dup_of(line) {
        d
    } else if line.contains("dropped:") {
        "dropped".into()
    } else if line.contains("check:project-stage-check ") {
        "met".into()
    } else {
        "done".into()
    };
    RawRow {
        row: Row {
            state: if mark == "done" { "closed" } else { "open" }.into(),
            id: marker_token(line).unwrap_or("-").to_string(),
            mark: mark.into(),
            close,
            prio: prio_of(line).unwrap_or("-").to_string(),
            from: "-".into(),
            ..Row::default()
        },
        agent_file,
        text: line.to_string(),
        was: Vec::new(),
    }
}

/// Read a detail line under row `r`: its first from line, or a `was:` line. False for any other.
fn detail(r: &mut RawRow, line: &str) -> bool {
    if r.row.from == "-" {
        if let Some(f) = from_line(line) {
            r.row.from = f.to_string();
            return true;
        }
    }
    let body = line.trim_start_matches([' ', '\t']);
    match body.strip_prefix("was: ").filter(|w| !w.is_empty()) {
        Some(w) if body.len() < line.len() => {
            r.was.push(w.to_string());
            true
        }
        _ => false,
    }
}

/// The id token of the trailing `<!-- -->` marker, read whole as notes' marker_token does.
fn marker_token(line: &str) -> Option<&str> {
    let c = &line[line.rfind("<!--")? + 4..];
    let c = c.find("-->").map_or(c, |e| &c[..e]);
    let spaced = c.char_indices().find_map(|(i, ch)| {
        (ch == ' ' || ch == '\t')
            .then(|| &c[i + 1..])
            .filter(|r| r.starts_with("id:"))
    });
    let at = if c.starts_with("id:") {
        Some(c)
    } else {
        spaced
    }?;
    let tok = &at[3..];
    let tok = &tok[..tok.find([' ', '\t']).unwrap_or(tok.len())];
    (!tok.is_empty()).then_some(tok)
}

/// `[a-z0-9]+-[0-9]+` at the start of `s`: its length.
fn row_id_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let a = b
        .iter()
        .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .count();
    if a == 0 || b.get(a) != Some(&b'-') {
        return None;
    }
    let d = b[a + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
    // `[a-z0-9]+` cannot hold the `-`, so a run of letters and digits up to it is the one parse.
    (d > 0).then_some(a + 1 + d)
}

/// Every `#of/<id>` the line names.
fn of_ids(line: &str) -> Vec<String> {
    line.match_indices("#of/")
        .filter_map(|(i, _)| {
            let s = &line[i + 4..];
            row_id_len(s).map(|n| s[..n].to_string())
        })
        .collect()
}

/// The first `dup:<id>` in the line.
fn dup_of(line: &str) -> Option<String> {
    line.match_indices("dup:").find_map(|(i, _)| {
        let s = &line[i + 4..];
        row_id_len(s).map(|n| format!("dup:{}", &s[..n]))
    })
}

/// The first `#urgent`, `#high`, `#normal` or `#low` word.
fn prio_of(line: &str) -> Option<&'static str> {
    line.match_indices('#').find_map(|(i, _)| {
        let s = &line[i + 1..];
        ["urgent", "high", "normal", "low"].into_iter().find(|p| {
            s.strip_prefix(p)
                .is_some_and(|r| r.is_empty() || r.starts_with([' ', '\t']))
        })
    })
}

/// `^[ \t]+from project-stage-check [^ ]+ --file[,:] `: the rest of the line.
fn from_line(line: &str) -> Option<&str> {
    let body = line.trim_start_matches([' ', '\t']);
    if body.len() == line.len() {
        return None;
    }
    let rest = body.strip_prefix("from project-stage-check ")?;
    let sp = rest.find(' ').filter(|n| *n > 0)?;
    let tail = &rest[sp..];
    tail.strip_prefix(" --file, ")
        .or_else(|| tail.strip_prefix(" --file: "))
}

/// `cut -f3`: field 3 of a tab-separated line, the whole line when it has no tab.
fn cut3(line: &str) -> &str {
    if line.contains('\t') {
        crate::field(line, 2)
    } else {
        line
    }
}

/// `notes row parse` of these lines, field 3 of each answer; None when it fails or answers short.
fn row_titles(lines: &[String]) -> Option<Vec<String>> {
    let mut input = lines.join("\n");
    input.push('\n');
    let mut child = crate::spawn(
        Command::new("notes")
            .args(["row", "parse"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit()),
    )
    .ok()?;
    let mut stdin = child.stdin.take()?;
    let writer =
        std::thread::spawn(move || std::io::Write::write_all(&mut stdin, input.as_bytes()));
    let mut out = String::new();
    let read = std::io::Read::read_to_string(child.stdout.as_mut()?, &mut out);
    let _ = writer.join();
    let ok = child.wait().ok()?.success();
    let got: Vec<String> = out.lines().map(|l| cut3(l).to_string()).collect();
    (read.is_ok() && ok && got.len() == lines.len()).then_some(got)
}

/// The task rows of the sheet and its frozen version notes (`versions/`, `agent/versions/`). Err
/// (said) when `notes row parse` fails or answers short.
pub(super) fn sheet_rows(file_lab: &str) -> R<Vec<Row>> {
    let raw = raw_rows(&sheet_files(file_lab), &format!("{file_lab}/agent/"));
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let short = || {
        die("notes row parse failed or answered short (an old notes? notes-bootstrap --build-only)")
    };
    let titles =
        row_titles(&raw.iter().map(|r| r.text.clone()).collect::<Vec<_>>()).ok_or_else(short)?;
    // Each `was:` line on its own, row words without the marker, so it parses as an open row.
    let was_lines: Vec<String> = raw
        .iter()
        .flat_map(|r| {
            if r.was.is_empty() {
                vec!["- [ ] -".to_string()]
            } else {
                r.was.iter().map(|w| format!("- [ ] {w}")).collect()
            }
        })
        .collect();
    let mut was_titles = row_titles(&was_lines).ok_or_else(short)?.into_iter();
    Ok(raw
        .into_iter()
        .zip(titles)
        .map(|(r, title)| {
            let lane = if r.agent_file { "agent" } else { "human" };
            let was = if r.was.is_empty() {
                was_titles.next();
                "-".to_string()
            } else {
                let w: Vec<String> = was_titles.by_ref().take(r.was.len()).collect();
                w.join("\u{1e}")
            };
            Row {
                title,
                lane: crate::row_tags::owner(&r.text, lane),
                was,
                ..r.row
            }
        })
        .collect())
}

/// The sheet and the version notes that exist, `(path, text)` each.
fn sheet_files(file_lab: &str) -> Vec<(String, String)> {
    let mut paths = vec![std::path::PathBuf::from(format!("{file_lab}/README.md"))];
    for sub in ["versions", "agent/versions"] {
        paths.extend(super::md_files(&format!("{file_lab}/{sub}")));
    }
    paths
        .into_iter()
        .filter(|p| p.is_file())
        .map(|p| {
            let t = String::from_utf8_lossy(&std::fs::read(&p).unwrap_or_default()).into_owned();
            (p.to_string_lossy().into_owned(), t)
        })
        .collect()
}

/// The rows of `have` that hold one check row: its title or a title it was reworded or joined from
/// (exact, so a joined line holds only the gap it names), or a from line naming its stage or system
/// and check (`key`). A rollup row is never a twin, nor a row closed as `dup:` of a rollup or of
/// another twin, followed down its dup chain: the row the chain ends on holds the gap now, so a twin
/// merged into an open one leaves the gap open. A chain that leaves the twins, or loops, closes it.
pub(super) fn twins<'a>(
    have: &'a [Row],
    rollups: &[String],
    title: &str,
    key: &str,
) -> Vec<&'a Row> {
    let hit: Vec<&Row> = have
        .iter()
        .filter(|r| {
            (r.title == title || r.was.split('\u{1e}').any(|w| w == title) || r.from == key)
                && !rollups.contains(&r.id)
        })
        .collect();
    let to = |r: &Row| r.close.strip_prefix("dup:").unwrap_or("").to_string();
    let at = |id: &str| hit.iter().rposition(|r| r.id == id);
    hit.iter()
        .copied()
        .filter(|r| {
            let mut j = to(r);
            for _ in 0..hit.len() {
                if j.is_empty() {
                    break;
                }
                if rollups.contains(&j) {
                    return false;
                }
                let Some(k) = at(&j) else { break };
                let next = to(hit[k]);
                if next.is_empty() {
                    return false;
                }
                j = next;
            }
            true
        })
        .collect()
}

/// How a gap's twins hold it: `closed` (one closed by hand: a gap the human dropped stays dropped;
/// one this check closed on a PASS is no twin, so a regression is filed again), `open` or `new`,
/// with the agent twins open and closed.
pub(super) fn held(t: &[&Row]) -> (&'static str, usize, usize) {
    let closed: Vec<&&Row> = t
        .iter()
        .filter(|r| r.state == "closed" && r.close != "met")
        .collect();
    let open: Vec<&&Row> = t.iter().filter(|r| r.state == "open").collect();
    let ac = closed.iter().filter(|r| r.lane == "agent").count();
    let ao = open.iter().filter(|r| r.lane == "agent").count();
    let state = if !closed.is_empty() {
        "closed"
    } else if !open.is_empty() {
        "open"
    } else {
        "new"
    };
    (state, ao, ac)
}

/// The detail lines under the row with this id on the sheet, trimmed, up to its first child row.
pub(super) fn brief_of(file_lab: &str, id: &str) -> Vec<String> {
    let text = String::from_utf8_lossy(
        &std::fs::read(format!("{file_lab}/README.md")).unwrap_or_default(),
    )
    .into_owned();
    brief_in(&text, id)
}

pub(super) fn brief_in(text: &str, id: &str) -> Vec<String> {
    let mut on = false;
    let mut out = Vec::new();
    let names = |l: &str| {
        let pat = format!("id:{id}");
        l.match_indices(&pat)
            .any(|(i, _)| !l[i + pat.len()..].starts_with(|c: char| c.is_ascii_digit()))
    };
    for l in text.lines() {
        let row = task_indent(l).is_some();
        if on && (row || l.starts_with(|c: char| c != ' ' && c != '\t')) {
            break;
        }
        if on {
            let t = l.trim_matches([' ', '\t']);
            if !t.is_empty() {
                out.push(t.to_string());
            }
            continue;
        }
        if row && names(l) {
            on = true;
        }
    }
    out
}

/// The title as the sheet stores it (`projects::row_title`): words that start with `#` dropped,
/// spaces collapsed, cut at a word to 80 characters (`propose`'s cut).
pub(super) fn title_of(t: &str) -> String {
    let s = t
        .split(' ')
        .filter(|w| !w.is_empty() && !w.starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ");
    if s.chars().count() <= 80 {
        return s;
    }
    let cut: String = s.chars().take(80).collect();
    match cut.rfind(' ') {
        Some(i) => cut[..i].to_string(),
        None => cut,
    }
}

/// The first row id in a notes answer's trailing marker, read whole as notes' marker_token does.
pub(super) fn marker_id(out: &str) -> String {
    out.lines()
        .find_map(marker_token)
        .unwrap_or_default()
        .to_string()
}

/// The title of a rollup's `#<stage>: <text>, check: <check>` line.
pub(super) fn gap_title(l: &str) -> String {
    let r = match l
        .strip_prefix('#')
        .and_then(|r| r.find(": ").map(|i| &r[i + 2..]))
    {
        Some(r) => r,
        None => l,
    };
    title_of(r.find(", check: ").map_or(r, |i| &r[..i]))
}
