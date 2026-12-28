//! `--file`: keep the check's gaps as rows. It reads this tool's own `--json`, the open epics from
//! `notes projects --stats --json` (the roadmap lists only epics with work in a version, so never a
//! fresh one) and the rows already on the sheets, and writes only through `notes ptask`, whose twin
//! check holds a concurrent run off an open row. A stage's gaps go on one rollup row (`rollup`), a
//! system's each on its own row (`systems`). With `--json` every report line goes to stderr and the
//! one JSON object to stdout at the end.

use super::{
    at_least, die, front_page, head_tag, ladder_text, notes_out, notes_quiet, notes_stages, Ctx, R,
    STAGE_WHY,
};
use crate::json::Value;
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

/// The rows of these files, as sheet_rows' awk read them: `files` are `(path, under agent/)`.
pub(super) fn raw_rows(files: &[(String, String)], agent_dir: &str) -> Vec<RawRow> {
    let mut out: Vec<RawRow> = Vec::new();
    let mut of: Vec<String> = Vec::new();
    for (path, text) in files {
        let agent_file = path.starts_with(agent_dir);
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
                let n = out.len();
                stack.push((ind, n));
                let m = line[ind + 3..].chars().next().unwrap_or(' ');
                let mark = match m {
                    '/' => "doing",
                    'x' | 'X' => "done",
                    _ => "todo",
                };
                of.extend(of_ids(line));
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
                out.push(RawRow {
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
                });
                cur = Some(n);
                continue;
            }
            if let Some(k) = cur {
                if out[k].row.from == "-" {
                    if let Some(f) = from_line(line) {
                        out[k].row.from = f.to_string();
                        continue;
                    }
                }
                let body = line.trim_start_matches([' ', '\t']);
                if body.len() < line.len() {
                    if let Some(w) = body.strip_prefix("was: ").filter(|w| !w.is_empty()) {
                        out[k].was.push(w.to_string());
                        continue;
                    }
                }
            }
            if line.starts_with(|c: char| c != ' ' && c != '\t') {
                cur = None;
                stack.clear();
            }
        }
    }
    for r in &mut out {
        if of.contains(&r.row.id) {
            r.row.kids = true;
        }
    }
    out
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
    let mut paths = vec![format!("{file_lab}/README.md")];
    for sub in ["versions", "agent/versions"] {
        let mut v: Vec<String> = std::fs::read_dir(format!("{file_lab}/{sub}"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                !n.starts_with('.') && n.ends_with(".md")
            })
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        v.sort();
        paths.extend(v);
    }
    let files: Vec<(String, String)> = paths
        .into_iter()
        .filter(|p| std::path::Path::new(p).is_file())
        .map(|p| {
            let t = String::from_utf8_lossy(&std::fs::read(&p).unwrap_or_default()).into_owned();
            (p, t)
        })
        .collect();
    let raw = raw_rows(&files, &format!("{file_lab}/agent/"));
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
    let was_titles = row_titles(&was_lines).ok_or_else(short)?;
    let mut at = 0;
    Ok(raw
        .into_iter()
        .zip(titles)
        .map(|(r, title)| {
            let lane = if r.agent_file { "agent" } else { "human" };
            let was = if r.was.is_empty() {
                at += 1;
                "-".to_string()
            } else {
                let w: Vec<String> = was_titles[at..at + r.was.len()].to_vec();
                at += r.was.len();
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

/// The first word of an epic's title, `,` then `:` trimmed off its end: the stage it is for.
fn epic_stage(e: &Value) -> String {
    let w = e.str_at("title").split(' ').next().unwrap_or("");
    let w = w.strip_suffix(',').unwrap_or(w);
    w.strip_suffix(':').unwrap_or(w).to_string()
}

/// An epic's id as `jq -r` prints it, empty for none.
fn epic_id(e: &Value) -> String {
    match e.at("id") {
        Value::Null | Value::Bool(false) => String::new(),
        v => v.text(),
    }
}

/// One FAIL or PASS row: `target area text check key`, the key what its from line reads after
/// `--file, `, and an N/A or PASS result for a systems pass.
#[derive(Clone)]
struct Gap {
    target: String,
    area: String,
    full: String,
    chk: String,
    key: String,
    res: String,
}

/// The state of one `--file` run.
struct Filer<'a> {
    c: &'a Ctx,
    epics: Vec<Value>,
    have: Vec<Row>,
    rollups: Vec<String>,
    check: Value,
    target: String,
    gaps: Vec<Gap>,
    passes: Vec<Gap>,
    today: String,
    to_err: bool,
    ladder: String,
    n: usize,
    filed: usize,
    had: usize,
    closed: usize,
    failed: usize,
    met: usize,
    opened: usize,
    fopen: usize,
    fclosed: usize,
    folded: usize,
    listed_says: String,
    epic: String,
}

impl Filer<'_> {
    /// A report line: stdout, or stderr under `--json`.
    fn say(&self, s: &str) {
        if self.to_err {
            eprintln!("{s}");
        } else {
            println!("{s}");
        }
    }

    fn name(&self) -> &str {
        &self.c.a.name
    }

    fn board(&self) -> &str {
        &self.c.board
    }

    fn ptask(&self, args: &[&str]) -> i32 {
        let mut all = vec!["ptask", self.board(), "--owner", "agent"];
        all.extend_from_slice(args);
        notes_quiet(&all)
    }
}

/// The open epics of the board, as `notes projects --stats --json` lists them.
fn epics(board: &str) -> R<Vec<Value>> {
    let failed = || die("notes projects --stats --json failed");
    let (rc, out) = crate::code_and_out(
        Command::new("notes")
            .args(["projects", "--stats", "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    if rc != 0 {
        return Err(failed());
    }
    let all = crate::json::parse(&out).ok_or_else(failed)?;
    let want = board.to_lowercase();
    let items: Vec<&Value> = match &all {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
        _ => return Err(failed()),
    };
    Ok(items
        .into_iter()
        .filter(|p| {
            p.at("name")
                .as_str()
                .is_some_and(|n| n.to_lowercase() == want)
        })
        .flat_map(|p| p.at("epics").items().to_vec())
        .collect())
}

/// This tool's own `--json` for the project, run again; Err with its exit code past 1.
fn own_check(args: &[String]) -> R<Value> {
    let exe = crate::front::own_exe().unwrap_or_else(|_| "project-stage-check".into());
    let (rc, out) = crate::code_and_out(
        Command::new(exe)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::inherit()),
    );
    if rc > 1 {
        return Err(rc);
    }
    crate::json::parse(&out).ok_or_else(|| die("the check's --json did not parse"))
}

pub(super) fn file_gaps(c: &Ctx) -> R<i32> {
    let name = &c.a.name;
    if c.file_lab.is_empty() {
        return Err(die(&format!(
            "\"{name}\" has no lab sheet and no project-map board to file rows on"
        )));
    }
    let epics = epics(&c.board)?;
    let have = sheet_rows(&c.file_lab)?;
    let rollups: Vec<String> = have
        .iter()
        .filter(|r| r.from.starts_with("the stages.md rows "))
        .map(|r| r.id.clone())
        .collect();
    let mut f = Filer {
        c,
        epics,
        have,
        rollups,
        check: Value::Null,
        target: c.a.target.clone(),
        gaps: Vec::new(),
        passes: Vec::new(),
        today: crate::clock::local_day(crate::clock::now_f64() as i64),
        to_err: c.a.json,
        ladder: String::new(),
        n: 0,
        filed: 0,
        had: 0,
        closed: 0,
        failed: 0,
        met: 0,
        opened: 0,
        fopen: 0,
        fclosed: 0,
        folded: 0,
        listed_says: String::new(),
        epic: String::new(),
    };
    let row = |target: &str, area: &str, x: &Value, key: String, res: &str| Gap {
        target: target.into(),
        area: area.into(),
        full: x
            .at(if c.a.systems {
                "criterion"
            } else {
                "requirement"
            })
            .text_or_empty(),
        chk: x.at("check").text_or_empty(),
        key,
        res: res.into(),
    };
    if c.a.systems {
        let mut args = vec![name.clone(), "--systems".into()];
        if !c.a.only.is_empty() {
            args.extend(["--system".into(), c.a.only.clone()]);
        }
        args.push("--json".into());
        f.check = own_check(&args)?;
        for s in f.check.at("systems").items() {
            let id = s.at("id").text_or_empty();
            for x in s.at("criteria").items() {
                let r = x.str_at("result");
                let key = format!("systems.md {id}, check: {}", x.at("check").text_or_empty());
                match r {
                    "FAIL" => f.gaps.push(row(&id, &id, x, key, "")),
                    "PASS" | "N/A" => f.passes.push(row(&id, &id, x, key, r)),
                    _ => {}
                }
            }
        }
    } else {
        let ladder = notes_stages();
        f.ladder = ladder_text();
        // With no --stage, the target is the highest of the stage after the declared one and the
        // stages the open `epic(stage):` rows name: an epic opened by hand for a later stage keeps
        // its work coming, and a leftover epic for a stage already passed never pins the target
        // below the next. The check of a stage holds every row below it, so a regression at today's
        // stage is filed too. prod has no next: it checks itself.
        if f.target.is_empty() {
            let l: Vec<&str> = ladder.split(' ').collect();
            let page = front_page(&c.lab)?;
            let Some(declared) = head_tag(&page, &l) else {
                return Err(die(&format!("\"{name}\" declares no stage; pass --stage")));
            };
            let i = l.iter().position(|s| *s == declared).unwrap_or(0);
            let top = f
                .epics
                .iter()
                .filter(|e| e.str_at("system") == "stage")
                .filter_map(|e| l.iter().position(|s| *s == epic_stage(e)))
                .chain([(i + 1).min(l.len().saturating_sub(1))])
                .max()
                .unwrap_or(0);
            f.target = l.get(top).copied().unwrap_or("").to_string();
        }
        let mut args = vec![name.clone()];
        if !f.target.is_empty() {
            args.extend(["--stage".into(), f.target.clone()]);
        }
        args.push("--json".into());
        f.check = own_check(&args)?;
        f.target = f.check.at("stage").text_or_empty();
        let t = f.target.clone();
        for x in f.check.at("requirements").items() {
            let st = x.at("stage").text_or_empty();
            let key = format!("stages.md #{st}, check: {}", x.at("check").text_or_empty());
            match x.str_at("result") {
                "FAIL" => f.gaps.push(row(&t, &st, x, key, "")),
                "PASS" => f.passes.push(row(&t, &st, x, key, "")),
                _ => {}
            }
        }
    }
    // On another project's board a row names its repo, in its text and key, or two repos' rows
    // would read as one.
    if c.board != *name {
        for g in f.gaps.iter_mut().chain(f.passes.iter_mut()) {
            g.full = format!("{name}: {}", g.full);
            g.key = format!("{name}: {}", g.key);
        }
    }
    // A text that also fails (two rows or systems sharing a text) is a gap, never met.
    let failing: Vec<String> = f.gaps.iter().map(|g| g.full.clone()).collect();
    f.passes
        .retain(|p| !p.full.is_empty() && !failing.contains(&p.full));
    f.close_met();
    if c.a.systems {
        f.systems();
    } else {
        f.rollup();
    }
    let json = c.a.json.then(|| {
        let mut out = f.check.clone();
        out.put("filed_open", crate::json::count(f.fopen));
        out.put("filed_closed", crate::json::count(f.fclosed));
        out.to_json()
    });
    let mut sum = if c.a.systems {
        let only = if c.a.only.is_empty() {
            String::new()
        } else {
            format!(" {}", c.a.only)
        };
        format!(
            "file: {name} systems{only}: {} failing, {} filed, {} already open, {} closed or dropped, {} met and closed",
            f.n, f.filed, f.had, f.closed, f.met
        )
    } else {
        let mut s = format!(
            "file: {name} #{}: {} failing, {}, {} held by their own row, {} closed or dropped, {} met and closed",
            f.target, f.n, f.listed_says, f.had, f.closed, f.met
        );
        if f.folded != 0 {
            s.push_str(&format!(", {} folded", f.folded));
        }
        s
    };
    if f.opened != 0 {
        sum.push_str(&format!(", {} epic opened", f.opened));
    }
    if f.failed != 0 {
        sum.push_str(&format!(", {} failed", f.failed));
    }
    f.say(&sum);
    if let Some(j) = json {
        println!("{j}");
    }
    Ok(if f.failed == 0 { 0 } else { 1 })
}

trait TextOrEmpty {
    fn text_or_empty(&self) -> String;
}

impl TextOrEmpty for Value {
    /// `. // "" | tostring`.
    fn text_or_empty(&self) -> String {
        match self {
            Value::Null | Value::Bool(false) => String::new(),
            v => v.text(),
        }
    }
}

impl Filer<'_> {
    /// A row of its own closes once its check passes: an open agent-sheet twin of a PASS row, closed
    /// by its id with the check as proof.
    fn close_met(&mut self) {
        let sys = if self.c.a.systems { " --systems" } else { "" };
        for p in self.passes.clone() {
            let title = title_of(&p.full);
            let ids: Vec<Row> = twins(&self.have, &self.rollups, &title, &p.key)
                .into_iter()
                .cloned()
                .collect();
            for r in ids {
                if r.lane != "agent" {
                    continue;
                }
                if r.state == "closed" {
                    self.fclosed += 1;
                    continue;
                }
                if r.id == "-" {
                    continue;
                }
                let res = if p.res.is_empty() { "PASS" } else { &p.res };
                let proof = format!(
                    "check:project-stage-check {}{sys} {res} {}",
                    self.name(),
                    self.today
                );
                if self.ptask(&["done", &r.id, "--proof", &proof]) == 0 {
                    self.met += 1;
                    self.fclosed += 1;
                    self.say(&format!("met     {:<10}  {title}", r.id));
                } else {
                    self.failed += 1;
                    self.say(&format!(
                        "error   {:<10}  {title} (ptask done failed)",
                        r.id
                    ));
                }
            }
        }
    }

    /// Each failing systems.md row on its own agent row, under its system's epic, or bare for `notes
    /// ptask add` to link the standing epic (standing.rs).
    fn systems(&mut self) {
        for g in self.gaps.clone() {
            self.n += 1;
            let title = title_of(&g.full);
            let t = twins(&self.have, &self.rollups, &title, &g.key);
            let (state, ao, ac) = held(&t);
            self.fopen += ao;
            self.fclosed += ac;
            let area = &g.area;
            match state {
                "closed" => {
                    self.closed += 1;
                    self.say(&format!("closed  {area:<10}  {title}"));
                    continue;
                }
                "open" => {
                    self.had += 1;
                    self.say(&format!("open    {area:<10}  {title}"));
                    continue;
                }
                _ => {}
            }
            let epic = self
                .epics
                .iter()
                .find(|e| e.str_at("system") == g.target)
                .map(epic_id)
                .unwrap_or_default();
            // No priority tag: `agentctl-inbox-triage --backlog --priority` judges the row by its cost.
            let of = if epic.is_empty() {
                String::new()
            } else {
                format!(" #of/{epic}")
            };
            let row = format!("chore({area}): {title}{of} #size/s");
            let text = format!("from project-stage-check {} --file, {}", self.name(), g.key);
            let mut args = vec!["add", row.as_str()];
            // A cut title keeps the whole requirement on a detail line.
            if title != g.full {
                args.extend(["--detail", g.full.as_str()]);
            }
            args.extend(["--detail", text.as_str(), "--origin", "project-stage-check"]);
            match self.ptask(&args) {
                0 => {
                    self.filed += 1;
                    self.fopen += 1;
                    self.say(&format!("filed   {area:<10}  {title}"));
                }
                3 => {
                    self.had += 1;
                    self.say(&format!("open    {area:<10}  {title}"));
                }
                4 => {
                    self.filed += 1;
                    self.say(&format!("outbox  {area:<10}  {title}"));
                }
                rc => {
                    self.failed += 1;
                    self.say(&format!(
                        "error   {area:<10}  {title} (ptask add exit {rc})"
                    ));
                }
            }
        }
    }

    /// File `epic(stage): <stage> to standard` on the human sheet and give its id. The epic tree is
    /// the system's to keep (lifecycle.md, "What an epic is"), so a stage with gaps never waits on a
    /// human to open its epic. Err 4: it waits in the outbox for inbox-triage, so it has no id yet.
    fn stage_epic(&self, stage: &str) -> Result<String, i32> {
        let text = format!("epic(stage): {stage} to standard");
        let (rc, out) = notes_out(&[
            "ptask",
            self.board(),
            "add",
            &text,
            "--origin",
            "project-stage-check",
        ]);
        if rc == 4 {
            eprintln!("outbox  {stage:<10}  {stage} to standard, no id until triage files it");
            return Err(4);
        }
        let id = marker_id(&out);
        if rc != 0 || id.is_empty() {
            return Err(1);
        }
        eprintln!("epic    {stage:<10}  {stage} to standard ({id})");
        Ok(id)
    }

    /// Set `epic` to the open stage epic of the target, filing it first when there is none; false
    /// when that failed.
    fn target_epic(&mut self) -> bool {
        self.epic = self
            .epics
            .iter()
            .find(|e| e.str_at("system") == "stage" && epic_stage(e) == self.target)
            .map(epic_id)
            .unwrap_or_default();
        if !self.epic.is_empty() {
            return true;
        }
        match self.stage_epic(&self.target.clone()) {
            Ok(id) => {
                self.epic = id;
                self.opened += 1;
                true
            }
            Err(4) => {
                self.epic.clear();
                true
            }
            Err(_) => {
                self.failed += 1;
                self.say(&format!(
                    "error   {:<10}  meet the {} stage standard (could not file the stage epic)",
                    "rollup", self.target
                ));
                false
            }
        }
    }

    fn of_epic(&self) -> String {
        if self.epic.is_empty() {
            String::new()
        } else {
            format!(" #of/{}", self.epic)
        }
    }

    /// A gate that blocks makes the rollup #high over #low, #normal or none; one that does not leaves
    /// its priority to the triager's rubric, save a #high on a rollup it retitles to a stage that does
    /// not block yet: the lower stage's gate most likely set it, and since no tag says who did, the
    /// retitle clears it for the triager to judge again. Clearing #high only then, never on every
    /// pass, keeps a #high the triager judged from flapping. #urgent stays, and so does a tag on a row
    /// the open sprint holds (stages.md, Frozen rows): the cut carries it. False only when the tag
    /// failed otherwise.
    fn retag(&self, rid: &str, rprio: &str, prio: &str, retitled: bool) -> bool {
        let mut args: Vec<String> = Vec::new();
        if !prio.is_empty() {
            if !matches!(rprio, "low" | "normal" | "-") {
                return true;
            }
            args.extend(["--why".into(), STAGE_WHY.into()]);
            if rprio != "-" {
                args.extend(["--remove".into(), rprio.into()]);
            }
        } else {
            if !(retitled && rprio == "high") {
                return true;
            }
            // A reason with no priority is refused, so the row's #why/ goes with its #high.
            args.extend(["--remove".into(), "high".into()]);
            let (rc, list) = crate::code_and_out(
                Command::new("notes")
                    .args(["ptask", self.board(), "--owner", "agent", "list"])
                    .stdin(Stdio::null())
                    .stderr(Stdio::null()),
            );
            if rc != 0 {
                return false;
            }
            let pat = format!("id:{rid} ");
            if let Some(why) = list.lines().find(|l| l.contains(&pat)).and_then(why_tag) {
                args.extend(["--remove".into(), why]);
            }
        }
        let mut cmd = Command::new("notes");
        cmd.args(["ptask", self.board(), "--owner", "agent", "tag", rid])
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let got = crate::output(&mut cmd);
        if got.as_ref().is_ok_and(|o| o.status.success()) {
            return true;
        }
        let err = got
            .map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
            .unwrap_or_default();
        if err.contains("sprint: the cut carries open rows") {
            self.say(&format!("held    {rid:<10}  meet the {} stage standard, #{rprio} kept: the open sprint holds it", self.target));
            return true;
        }
        self.say(&format!(
            "error   {rid:<10}  meet the {} stage standard (ptask tag failed)",
            self.target
        ));
        false
    }

    /// A stage's gaps on one agent row, `chore(stage): meet the <target> stage standard`, its brief a
    /// from line, a `goal:` line and a `check:` line, then one `#<stage>: <requirement>, check:
    /// <check>` line per gap. A run rewrites that list in place, retitles a rollup of a lower stage
    /// when the target rises, folds into it each open row this check filed for one of its gaps
    /// (`drop --dup`, undone by `reopen`), and closes it once no gap is left to list. A gap closed by
    /// hand, or held by an open row this check cannot fold (in progress, with children, on the human
    /// sheet, or with no from line), stays off the list. A rollup closed by hand is not filed again
    /// for its stage.
    fn rollup(&mut self) {
        let t = self.target.clone();
        let name = self.name().to_string();
        let head = format!("the stages.md rows this project fails for #{t}, one a line; a met row leaves the list and the row closes when none is left");
        let prio = if self.check.at("blocks") == &Value::Bool(true) {
            "high"
        } else {
            ""
        };
        let pass_lines: Vec<String> = self
            .passes
            .iter()
            .filter(|p| !p.full.is_empty())
            .map(|p| format!("#{}: {}, check: {}", p.area, p.full, p.chk))
            .collect();
        let mut lines: Vec<String> = Vec::new();
        let mut folds: Vec<(String, String)> = Vec::new();
        for g in self.gaps.clone() {
            self.n += 1;
            let title = title_of(&g.full);
            let tw = twins(&self.have, &self.rollups, &title, &g.key);
            let (state, ao, ac) = held(&tw);
            let area = &g.area;
            if state == "closed" {
                self.closed += 1;
                self.fopen += ao;
                self.fclosed += ac;
                self.say(&format!("closed  {area:<10}  {title}"));
                continue;
            }
            let holder = tw.iter().find(|r| {
                r.state == "open"
                    && !(r.lane == "agent"
                        && r.mark == "todo"
                        && !r.kids
                        && r.from != "-"
                        && r.id != "-")
            });
            if let Some(h) = holder {
                let id = if h.id == "-" {
                    "a row with no id"
                } else {
                    &h.id
                };
                self.had += 1;
                self.fopen += ao;
                self.say(&format!("open    {area:<10}  {title} (held by {id})"));
                continue;
            }
            lines.push(format!("#{area}: {}, check: {}", g.full, g.chk));
            folds.extend(
                tw.iter()
                    .filter(|r| r.state == "open")
                    .map(|r| (r.id.clone(), title.clone())),
            );
        }

        // The open rollups at or below the target: the target's own is kept, else the highest below it.
        let ladder: Vec<&str> = self.ladder.split_whitespace().collect();
        let (mut rid, mut rstage, mut rmark, mut rprio) =
            (String::new(), String::new(), String::new(), String::new());
        let mut others: Vec<(String, String)> = Vec::new();
        for r in self.have.iter().filter(|r| {
            r.state == "open" && r.lane == "agent" && r.from.starts_with("the stages.md rows ")
        }) {
            let s = r
                .from
                .find('#')
                .map_or(r.from.as_str(), |i| &r.from[i + 1..]);
            let s = s.find(',').map_or(s, |i| &s[..i]).to_string();
            if !at_least(&ladder, &t, &s) {
                continue;
            }
            if rid.is_empty() || (rstage != t && at_least(&ladder, &s, &rstage)) {
                if !rid.is_empty() {
                    others.push((rid.clone(), rmark.clone()));
                }
                (rid, rstage, rmark, rprio) = (r.id.clone(), s, r.mark.clone(), r.prio.clone());
            } else {
                others.push((r.id.clone(), r.mark.clone()));
            }
        }

        let mut old: Vec<String>;
        if lines.is_empty() {
            self.listed_says = "0 listed".into();
            if rid.is_empty() {
                return;
            }
            // Nothing left to list: each open rollup closes, with the check as its proof; one in
            // progress is left to the session working it.
            let proof = if self.n == 0 {
                format!("check:project-stage-check {name} PASS {}", self.today)
            } else {
                format!("check:project-stage-check {name} --file, each gap left is held or closed by its own row, {}", self.today)
            };
            old = brief_of(&self.c.file_lab, &rid)
                .into_iter()
                .filter(|l| l.starts_with('#'))
                .collect();
            let all: Vec<(String, String)> = std::iter::once((rid.clone(), rmark.clone()))
                .chain(others.clone())
                .collect();
            for (id, mark) in all {
                if id.is_empty() {
                    continue;
                }
                if mark == "doing" {
                    self.say(&format!("open    {id:<10}  meet the {t} stage standard, no gap left but in progress, left as it is"));
                    if id == rid {
                        old.clear();
                    }
                    continue;
                }
                if self.ptask(&["done", &id, "--proof", &proof]) == 0 {
                    self.say(&format!("row     {id:<10}  meet the {t} stage standard, closed: no gap left to list"));
                    self.listed_says = format!("0 listed, {id} closed");
                } else {
                    self.failed += 1;
                    self.say(&format!(
                        "error   {id:<10}  meet the {t} stage standard (ptask done failed)"
                    ));
                }
            }
        } else {
            let brief = format!("from project-stage-check {name} --file: {head}\ngoal: meet the {t} stage standard\ncheck: every failing row of #{t} is listed, held or closed by its own row\n{}", lines.join("\n"));
            let mut ok = true;
            if rid.is_empty() {
                old = Vec::new();
                let want = format!("#{t},");
                let by_hand = self.have.iter().find(|r| {
                    r.state == "closed"
                        && r.lane == "agent"
                        && r.from.starts_with("the stages.md rows ")
                        && r.from.contains(&want)
                        && r.close != "met"
                        && !r
                            .close
                            .strip_prefix("dup:")
                            .is_some_and(|d| self.rollups.iter().any(|x| x == d))
                });
                if let Some(b) = by_hand {
                    let b = b.id.clone();
                    self.say(&format!("closed  {b:<10}  meet the {t} stage standard was closed by hand, so it is not filed again (notes ptask {name} reopen {b})"));
                    self.listed_says = format!("0 listed, {b} closed by hand");
                    return;
                }
                if !self.target_epic() {
                    self.listed_says = "0 listed".into();
                    return;
                }
                let tag = if prio.is_empty() {
                    String::new()
                } else {
                    format!(" #{prio}")
                };
                let row = format!(
                    "chore(stage): meet the {t} stage standard{} #size/m{tag}",
                    self.of_epic()
                );
                let mut args: Vec<&str> =
                    vec!["ptask", self.board(), "--owner", "agent", "add", &row];
                if !prio.is_empty() {
                    args.extend(["--why", STAGE_WHY]);
                }
                for l in brief.lines() {
                    args.extend(["--detail", l]);
                }
                args.extend(["--origin", "project-stage-check"]);
                let (rc, out) = notes_out(&args);
                // 3 is add's twin check (a concurrent run filed the rollup first, and its list
                // stands); 4 sent it to the outbox for inbox-triage.
                match rc {
                    3 => {
                        self.say(&format!(
                            "open    {:<10}  meet the {t} stage standard, filed by another run",
                            "rollup"
                        ));
                        self.listed_says = "0 listed, the rollup held by another run".into();
                        return;
                    }
                    4 => {
                        self.say(&format!("outbox  {:<10}  meet the {t} stage standard, in the outbox for inbox-triage", "rollup"));
                        self.listed_says = "0 listed, the rollup in the outbox".into();
                        return;
                    }
                    _ => {}
                }
                rid = marker_id(&out);
                if rc != 0 || rid.is_empty() {
                    self.failed += 1;
                    let no_id = if rc == 0 { ", no id" } else { "" };
                    self.say(&format!(
                        "error   {:<10}  meet the {t} stage standard (ptask add exit {rc}{no_id})",
                        "rollup"
                    ));
                    self.listed_says = "0 listed".into();
                    return;
                }
                self.say(&format!(
                    "row     {rid:<10}  meet the {t} stage standard, filed"
                ));
            } else {
                // A rollup of a lower stage is retitled before its list says the target, so a
                // failed retitle leaves the row as it was for the next run to retry.
                let mut retitled = false;
                if rstage != t {
                    if !self.target_epic() {
                        ok = false;
                    } else if self.ptask(&[
                        "edit",
                        &rid,
                        "--text",
                        &format!(
                            "chore(stage): meet the {t} stage standard{}",
                            self.of_epic()
                        ),
                    ]) == 0
                    {
                        retitled = true;
                        self.say(&format!("row     {rid:<10}  meet the {t} stage standard, retitled from #{rstage}"));
                    } else {
                        ok = false;
                        self.failed += 1;
                        self.say(&format!("error   {rid:<10}  meet the {t} stage standard (ptask edit --text failed)"));
                    }
                }
                let was = brief_of(&self.c.file_lab, &rid);
                if ok
                    && was.join("\n") != brief
                    && self.ptask(&["edit", &rid, "--brief", &brief]) != 0
                {
                    self.failed += 1;
                    ok = false;
                    self.say(&format!("error   {rid:<10}  meet the {t} stage standard (ptask edit --brief failed)"));
                }
                old = was.into_iter().filter(|l| l.starts_with('#')).collect();
                if !self.retag(&rid, &rprio, prio, retitled) {
                    self.failed += 1;
                }
            }
            // Nothing folds into a list that was not written: its gaps would be on neither.
            if !ok {
                self.listed_says = format!("the list on {rid} not written");
                return;
            }
            let mut news = 0;
            for l in &lines {
                let area = l.strip_prefix('#').unwrap_or(l);
                let area = area.find(": ").map_or(area, |i| &area[..i]);
                if old.contains(l) {
                    self.say(&format!("open    {area:<10}  {}", gap_title(l)));
                } else {
                    news += 1;
                    self.filed += 1;
                    self.say(&format!("filed   {area:<10}  {}", gap_title(l)));
                }
            }
            self.fopen += lines.len();
            self.listed_says = format!("{} listed on {rid} ({news} new)", lines.len());
            for (id, title) in &folds {
                if id.is_empty() {
                    continue;
                }
                if self.ptask(&["drop", id, "--dup", &rid]) == 0 {
                    self.folded += 1;
                    self.say(&format!("folded  {id:<10}  {title} (into {rid})"));
                } else {
                    self.failed += 1;
                    self.say(&format!(
                        "error   {id:<10}  {title} (ptask drop --dup {rid} failed)"
                    ));
                }
            }
            for (id, mark) in &others {
                if id.is_empty() {
                    continue;
                }
                if mark == "doing" {
                    self.say(&format!(
                        "open    {id:<10}  another stage rollup, in progress, left as it is"
                    ));
                    continue;
                }
                if self.ptask(&["drop", id, "--dup", &rid]) == 0 {
                    self.folded += 1;
                    self.say(&format!(
                        "folded  {id:<10}  another stage rollup (into {rid})"
                    ));
                } else {
                    self.failed += 1;
                    self.say(&format!(
                        "error   {id:<10}  another stage rollup (ptask drop --dup {rid} failed)"
                    ));
                }
            }
        }
        // The lines the list lost: met when that row passes now, else gone (closed or held by its
        // own row).
        for l in old.iter().filter(|l| !l.is_empty() && !lines.contains(l)) {
            if pass_lines.contains(l) {
                self.met += 1;
                self.say(&format!("met     {rid:<10}  {}", gap_title(l)));
            } else {
                self.say(&format!("gone    {rid:<10}  {}", gap_title(l)));
            }
        }
    }
}

/// The first `#why/<reason>` tag in a list line.
fn why_tag(line: &str) -> Option<String> {
    line.match_indices("#why/").next().map(|(i, _)| {
        let s = &line[i..];
        let n = 5 + s[5..]
            .bytes()
            .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
            .count();
        s[..n].to_string()
    })
}
