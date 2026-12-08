//! A task is one row type: `tasks::Row` (ar-8180, epic ar-7961). A second `table::Row` type that
//! holds tasks lists them in columns of its own, so the same work reads differently on two tabs.
//! The test reads every crate's source for `Row` impls and fails on one whose columns name a task.

use std::path::Path;

/// Column names that say a row is a task or one of its facts: the stage it sits at, the plan and
/// PR it ships, the session and the board row it runs as.
const TASK_COLUMNS: [&str; 9] = [
    "stage", "slug", "item", "task", "what", "session", "plan", "pr", "row",
];

/// A row type that names two of [`TASK_COLUMNS`] and is not a task, or is one whose reader has not
/// moved yet. Each carries its reason; the list only shrinks.
const NOT_YET_ONE: [(&str, &str); 3] = [
    (
        "SessionRow",
        "a tmux session, not a task: it names the item it runs",
    ),
    (
        "QueueRow",
        "the hub TUI Queue tab still draws it; the TUI moves to tasks::Row in the follow-up",
    ),
    (
        "Work",
        "the hub TUI Log > Work table still draws it; agent-web reads /api/tasks/work",
    ),
];

/// Every `.rs` source under `dir`, but this file, whose sample impls are not real ones.
fn sources(dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs")
            && p.file_name().is_some_and(|n| n != "one_type.rs")
        {
            out.extend(std::fs::read_to_string(&p).ok());
        }
    }
}

/// Each `impl ... Row for <Type>` with the quoted names in its `COLUMNS` array.
fn row_impls(src: &str) -> Vec<(String, Vec<String>)> {
    let mut found = vec![];
    let mut rest = src;
    while let Some(at) = rest.find("Row for ") {
        let line = rest[..at].rsplit('\n').next().unwrap_or("");
        let is_impl = line.trim_start().starts_with("impl");
        rest = &rest[at + "Row for ".len()..];
        if !is_impl {
            continue;
        }
        let name: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        // A top-level impl ends at the first brace in column 0.
        let body = &rest[..rest.find("\n}").unwrap_or(rest.len())];
        let Some(cols) = body.split("const COLUMNS").nth(1) else {
            continue;
        };
        let cols = cols.split("];").next().unwrap_or("");
        let names = cols
            .split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect();
        found.push((name, names));
    }
    found
}

#[test]
fn only_one_table_row_type_holds_tasks() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = vec![];
    for c in ["hub-core", "agent-web", "hub-tui"] {
        sources(&crates.join(c).join("src"), &mut files);
    }
    let mut task_rows: Vec<String> = files
        .iter()
        .flat_map(|f| row_impls(f))
        .filter(|(_, cols)| {
            TASK_COLUMNS
                .iter()
                .filter(|t| cols.iter().any(|c| c == *t))
                .count()
                >= 2
        })
        .map(|(name, _)| name)
        .collect();
    task_rows.sort();
    task_rows.dedup();
    let allowed: Vec<&str> = NOT_YET_ONE.iter().map(|(n, _)| *n).collect();
    let extra: Vec<&String> = task_rows
        .iter()
        .filter(|n| *n != "Row" && !allowed.contains(&n.as_str()))
        .collect();
    assert!(
        extra.is_empty(),
        "{extra:?} hold tasks in a Row of their own: read tasks::Row (/api/tasks) instead"
    );
    assert!(
        task_rows.iter().any(|n| n == "Row"),
        "the scan finds tasks::Row, so it can find a second"
    );
    let stale: Vec<&&str> = allowed
        .iter()
        .filter(|n| !task_rows.iter().any(|t| t == **n))
        .collect();
    assert!(
        stale.is_empty(),
        "{stale:?} no longer hold tasks: drop them from NOT_YET_ONE"
    );
}

#[test]
fn the_scan_reads_an_impl_and_its_columns() {
    let src = r#"
impl crate::table::Row for Ghost {
    const COLUMNS: &'static [&'static str] = &["stage", "pr", "name"];
}
impl<'a> Row for Other<'a> {
    const COLUMNS: &'static [&'static str] = &["a"];
}
// a Row for sentence in a comment is no impl
"#;
    let found = row_impls(src);
    assert_eq!(found.len(), 2, "the comment is no impl");
    assert_eq!(found[0].0, "Ghost");
    assert_eq!(found[0].1, ["stage", "pr", "name"]);
}
