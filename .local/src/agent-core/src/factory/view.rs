//! What `agent-core factory` prints: a definition, a project's changes and the check, as lines or JSON.

use std::path::Path;

use serde_json::{json, Value};

use super::{diff, leaves, load, projects};

/// The definition `project` runs on, a leaf per line with the file that set it, after a line with its
/// hash ([`super::hash`]).
pub fn show(dir: &Path, project: Option<&str>, as_json: bool) -> Result<Vec<String>, String> {
    let e = load(dir, project)?;
    if as_json {
        let all = json!({"project": project, "hash": e.hash(), "definition": e.value, "set_by": e.set_by});
        return Ok(vec![all.to_string()]);
    }
    let line = |(path, v): (String, Value)| {
        let file = e.set_by.get(&path).map_or("", String::as_str);
        format!("{path} = {v}  ({file})")
    };
    let head = format!("hash = {}", e.hash());
    Ok(std::iter::once(head)
        .chain(leaves(&e.value).into_iter().map(line))
        .collect())
}

/// What `project` changes from the base.
pub fn changes(dir: &Path, project: &str, as_json: bool) -> Result<Vec<String>, String> {
    let (base, own) = (load(dir, None)?, load(dir, Some(project))?);
    let changed = diff(&base.value, &own.value);
    if as_json {
        let rows: Vec<Value> = changed
            .iter()
            .map(|(p, a, b)| json!({"path": p, "base": a, "project": b}))
            .collect();
        return Ok(vec![Value::from(rows).to_string()]);
    }
    if changed.is_empty() {
        return Ok(vec![format!("{project} runs on the base definition")]);
    }
    let word = |v: &Option<Value>| v.as_ref().map_or("(none)".to_string(), Value::to_string);
    Ok(changed
        .iter()
        .map(|(p, a, b)| format!("{p}: {} -> {}", word(a), word(b)))
        .collect())
}

/// Whether the base and every project file are valid, and the lines that say so or name each fault.
/// `known` answers the project a name's work runs as, or why there is none: a file under any other name governs nothing.
pub fn check(
    dir: &Path,
    known: impl Fn(&str) -> Result<String, String>,
    as_json: bool,
) -> (bool, Vec<String>) {
    let (projects, mut faults) = match projects(dir) {
        Ok(p) => (p, Vec::new()),
        Err(e) => (Default::default(), vec![e]),
    };
    faults.extend(load(dir, None).err());
    for p in &projects {
        faults.extend(match known(p) {
            Ok(name) if name != *p => Some(format!(
                "projects/{p}.json: its work runs as {name}, so name it {name}.json"
            )),
            Ok(_) => load(dir, Some(p)).err(),
            Err(e) => Some(format!("projects/{p}.json: {e}")),
        });
    }
    let ok = faults.is_empty();
    let lines = if as_json {
        vec![json!({"ok": ok, "projects": projects, "faults": faults}).to_string()]
    } else if ok {
        vec![format!(
            "factory: the base and {} project file(s) are valid",
            projects.len()
        )]
    } else {
        faults
    };
    (ok, lines)
}
