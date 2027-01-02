//! sync-plans: a plan this session wrote to `_live` in the plans store gets its project's entry, a
//! relative link `<project>/<name> -> ../_live/<name>`, so it resolves in every clone. The project is
//! the one its `epic: <code>-N` line names, else the session's. A plan another project already
//! holds keeps that home. Runs as a Stop step (the plans the transcript names) and as
//! `sessions sync-plans`, the PostToolUse hook on Write and Edit (the file the tool wrote).

use super::{Stop, DAY};
use fleet_base::ere::Ere;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::SystemTime;

/// A plan file's path as a tool call or a transcript spells it.
const PLAN_PATH_RE: &str =
    r#"(\.claude(-[A-Za-z0-9_]+)?/plans|\.agent/plans/_live)/[^/[:space:]"\\]+\.md"#;

/// `sessions sync-plans`: the PostToolUse hook; always exits 0.
pub fn main() -> i32 {
    let mut stop = Stop::new(
        &fleet_base::stdin(),
        crate::wind_down::project(),
        super::Roots::live(),
    );
    if !stop.p.is_null() {
        sync(&mut stop);
    }
    0
}

/// Link the plans this Stop or tool call names into their project's folder.
pub(super) fn sync(stop: &mut Stop) {
    let re = Ere::new(PLAN_PATH_RE);
    let wrote = stop.p.at("tool_input").str_at("file_path").to_string();
    let named: Vec<String> = if !wrote.is_empty() {
        match re
            .each(&wrote)
            .last()
            .is_some_and(|m| wrote.ends_with(m.as_str()))
        {
            true => vec![agent_core::paths::base_name(Path::new(&wrote))],
            false => return,
        }
    } else {
        named_in(&re, &stop.transcript)
    };
    if named.is_empty() || stop.project.is_empty() {
        return;
    }
    let root = match agent_core::store_write_dir!("plans") {
        Ok(r) => r,
        Err(e) => return stop.note(&format!("sync-plans: {e:#}")),
    };
    let live = root.join("_live");
    let fresh = SystemTime::now().checked_sub(DAY);
    for f in agent_core::paths::files_named(&live, |n| named.iter().any(|b| b == n)) {
        if f.is_file() && fresh.is_some_and(|c| fleet_base::mtime(&f).is_some_and(|t| t > c)) {
            link(&root, &f, &stop.project);
        }
    }
}

/// The plan file names a transcript mentions.
fn named_in(re: &Ere, transcript: &Path) -> Vec<String> {
    let Ok(f) = fs::File::open(transcript) else {
        return Vec::new();
    };
    let mut out: Vec<String> = BufReader::new(f)
        .split(b'\n')
        .map_while(Result::ok)
        .map(|l| String::from_utf8_lossy(&l).into_owned())
        .filter(|l| l.contains("/plans"))
        .flat_map(|l| re.each(&l))
        .map(|m| agent_core::paths::base_name(Path::new(&m)))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Link `_live/<base>` into its project's folder, unless it is there or another project holds it.
fn link(root: &Path, plan: &Path, project: &str) {
    let base = agent_core::paths::base_name(plan);
    let target = Path::new("../_live").join(&base);
    let own = root.join(project);
    let epic = fs::read_to_string(plan)
        .ok()
        .and_then(|t| fleet_store::plans::epic_id(&t))
        .and_then(|id| {
            let code = id.rsplit_once('-')?.0.to_string();
            Some(crate::registry()?.of_code(&code)?.to_string())
        })
        .map(|p| root.join(p));
    let dest = epic.clone().unwrap_or_else(|| own.clone());
    let links_here = |dir: &Path| fs::read_link(dir.join(&base)).is_ok_and(|t| t == target);
    if links_here(&dest) {
        return;
    }
    // A plan whose epic names another project leaves the session's folder.
    if epic.is_some() && links_here(&own) {
        let _ = fs::remove_file(own.join(&base));
        let _ = fs::remove_dir(&own);
    }
    let held = agent_core::paths::subdirs(root).into_iter().any(|d| {
        let at = d.join(&base);
        d != root.join("_live") && d != dest && (at.is_file() || at.is_symlink())
    });
    if !held && fs::create_dir_all(&dest).is_ok() {
        let _ = crate::acct::link::link_over(&target, &dest.join(&base));
    }
}

#[cfg(test)]
#[path = "plans_tests.rs"]
mod tests;
