//! The tables of stages.md and systems.md, and the `--requirements` mode.

use super::{die, R};
use crate::json::{str_or_null, text, Value};

/// The cells of each row of the table under `## <section>`. A row starts with a lowercase id, so
/// the header and the `---` line never match. `\|` is a literal pipe inside a cell, as GitHub
/// markdown spells it. An unreadable doc has no rows.
pub(super) fn rows(doc: &str, section: &str) -> Vec<Vec<String>> {
    let text = std::fs::read(doc).unwrap_or_default();
    rows_of(&String::from_utf8_lossy(&text), section)
}

pub(super) fn rows_of(text: &str, section: &str) -> Vec<Vec<String>> {
    let want = format!("## {section}");
    let mut on = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with("## ") {
            on = line == want;
            continue;
        }
        if !on || !is_row(line) {
            continue;
        }
        let line = line.replace("\\|", "\u{1}");
        let cells: Vec<&str> = line.split('|').collect();
        out.push(
            cells[1..cells.len() - 1]
                .iter()
                .map(|c| c.trim_matches(' ').replace('\u{1}', "|"))
                .collect(),
        );
    }
    out
}

/// `^\| *[a-z][a-z-]* *\|`.
fn is_row(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('|') else {
        return false;
    };
    let rest = rest.trim_start_matches(' ');
    if !rest.starts_with(|c: char| c.is_ascii_lowercase()) {
        return false;
    }
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_lowercase() || c == '-');
    rest.trim_start_matches(' ').starts_with('|')
}

/// Cell `i` of a row, empty past its last.
pub(super) fn cell(row: &[String], i: usize) -> &str {
    row.get(i).map(String::as_str).unwrap_or("")
}

/// What a Check cell is.
#[derive(Debug, PartialEq, Clone, Copy)]
pub(super) enum Kind {
    Human,
    /// One whole code span: the shell inside it runs.
    Predicate,
    /// Anything else (a cell like "`regen-anchor.sh` marks it STALE" names a check and never runs).
    NotYet,
}

pub(super) fn kind_of(check: &str) -> Kind {
    if check == "human" {
        return Kind::Human;
    }
    match predicate(check) {
        Some(_) => Kind::Predicate,
        None => Kind::NotYet,
    }
}

/// The shell of a Check cell that is one whole code span.
pub(super) fn predicate(check: &str) -> Option<&str> {
    let inner = check.strip_prefix('`')?.strip_suffix('`')?;
    (!inner.contains('`')).then_some(inner)
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Human => "human",
            Kind::Predicate => "predicate",
            Kind::NotYet => "not-yet",
        }
    }
}

/// The Departments ids of stages.md, in order, as the error names them (each followed by a space).
pub(super) fn depts_text(stages_doc: &str) -> String {
    rows(stages_doc, "Departments")
        .iter()
        .map(|r| format!("{} ", cell(r, 0)))
        .collect()
}

/// Exit 2, said, when a Requirements row's Dept is not one of the Departments.
pub(super) fn known_dept(stages_doc: &str, depts: &str, dept: &str, req: &str) -> R<()> {
    if !dept.is_empty() && depts.split(' ').any(|d| d == dept) {
        return Ok(());
    }
    Err(die(&format!("the Requirements row \"{req}\" names Dept \"{dept}\", not one of the Departments in {stages_doc}: {depts}")))
}

/// The date of the first `Enforced from:` line, empty when none.
pub(super) fn enforced_from(stages_doc: &str) -> String {
    let text = std::fs::read(stages_doc).unwrap_or_default();
    String::from_utf8_lossy(&text)
        .lines()
        .find_map(|l| l.strip_prefix("Enforced from:"))
        .map(|r| {
            r.trim_start_matches(' ')
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '-')
                .collect()
        })
        .unwrap_or_default()
}

/// The backticked skill names in a requirement whose `<dir>/<name>/SKILL.md` exists, once each.
fn skills_of(req: &str, dir: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in code_words(req) {
        if std::path::Path::new(&format!("{dir}/{s}/SKILL.md")).is_file() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// grep -o '`[a-z][a-z0-9-]*`', the backticks dropped.
pub(super) fn code_words(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'`' && b.get(i + 1).is_some_and(u8::is_ascii_lowercase) {
            let mut j = i + 2;
            while j < b.len()
                && (b[j].is_ascii_lowercase() || b[j].is_ascii_digit() || b[j] == b'-')
            {
                j += 1;
            }
            if b.get(j) == Some(&b'`') {
                out.push(s[i + 1..j].to_string());
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// `--requirements`: the Requirements rows for no project.
pub(super) fn requirements(stages_doc: &str, json: bool) -> R<i32> {
    let dir = crate::var_or(
        "SKILLS_DIR",
        &format!("{}/.claude/skills", crate::var("HOME")),
    );
    let depts = depts_text(stages_doc);
    let mut reqs = Vec::new();
    for r in rows(stages_doc, "Requirements") {
        let (stage, app, req, check, dept) = (
            cell(&r, 0),
            cell(&r, 1),
            cell(&r, 2),
            cell(&r, 3),
            cell(&r, 4),
        );
        known_dept(stages_doc, &depts, dept, req)?;
        let skills = skills_of(req, &dir);
        reqs.push((
            stage.to_string(),
            app.to_string(),
            kind_of(check),
            skills,
            req.to_string(),
            check.to_string(),
            dept.to_string(),
        ));
    }
    if reqs.is_empty() {
        return Err(die(&format!("no Requirements rows in {stages_doc}")));
    }
    if !json {
        for (stage, app, kind, skills, req, _, _) in &reqs {
            let by = if skills.is_empty() {
                String::new()
            } else {
                format!(" (by {})", skills.join(" "))
            };
            println!("{stage:<5} {app:<10} {:<9} {req}{by}", kind.word());
        }
        return Ok(0);
    }
    let opt = |r: &[String], i: usize| r.get(i).map(|c| text(c)).unwrap_or(Value::Null);
    let departments = rows(stages_doc, "Departments")
        .iter()
        .map(|r| {
            Value::obj(vec![
                ("id", opt(r, 0)),
                ("title", opt(r, 1)),
                ("question", opt(r, 2)),
                ("owns", opt(r, 3)),
            ])
        })
        .collect();
    let requirements = reqs
        .into_iter()
        .map(|(stage, app, kind, skills, req, check, dept)| {
            Value::obj(vec![
                ("stage", text(&stage)),
                (
                    "applies",
                    Value::Arr(split_comma(&app).into_iter().map(|a| text(&a)).collect()),
                ),
                ("kind", text(kind.word())),
                (
                    "skills",
                    Value::Arr(skills.iter().map(|s| text(s)).collect()),
                ),
                ("requirement", text(&req)),
                ("check", text(&check)),
                ("dept", text(&dept)),
            ])
        })
        .collect();
    let out = Value::obj(vec![
        ("enforced_from", str_or_null(&enforced_from(stages_doc))),
        ("departments", Value::Arr(departments)),
        ("requirements", Value::Arr(requirements)),
    ]);
    println!("{}", out.to_pretty());
    Ok(0)
}

/// jq's `split(", ")`: none for an empty cell.
pub(super) fn split_comma(s: &str) -> Vec<String> {
    if s.is_empty() {
        return Vec::new();
    }
    s.split(", ").map(str::to_string).collect()
}
