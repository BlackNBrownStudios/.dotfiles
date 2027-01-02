//! Tonight's baseline, written to the inbox, and the counts taken over it.

use super::{json_file, stock, to_files, Night};
use fleet_base::json::Value;
use std::path::PathBuf;

/// The counts a night takes, each as jq printed it.
pub(super) struct Counts {
    skills: String,
    docs: String,
    dups: String,
    lessons_kb: u64,
    chains: usize,
    pub(super) knowledge: Value,
    /// Tonight's docs over a cap, longest first (stock::DOCS_OVER); None when no list was taken.
    over_cap: Option<Vec<String>>,
}

impl Counts {
    pub(super) fn summary(&self) -> String {
        format!(
            "skills {}, global docs {}, restated pairs {}, lessons {} KB, correction chains {}, knowledge {}, docs over cap {}",
            self.skills,
            self.docs,
            self.dups,
            self.lessons_kb,
            self.chains,
            self.knowledge.text(),
            self.over_cap.as_ref().map_or("?".into(), |d| d.len().to_string())
        )
    }

    /// Each drifted area by its baseline file, with its part of the summary. The lessons size rides
    /// with the chains, since a chain is folded in a lessons file; on its own it is a figure, not
    /// drift.
    pub(super) fn said(&self) -> Vec<(&'static str, String)> {
        let k = self.knowledge.text();
        [
            ("skills", &self.skills, format!("skills {}", self.skills)),
            ("docs", &self.docs, format!("global docs {}", self.docs)),
            ("dups", &self.dups, format!("restated pairs {}", self.dups)),
            (
                "chains",
                &self.chains.to_string(),
                format!(
                    "correction chains {}, lessons {} KB",
                    self.chains, self.lessons_kb
                ),
            ),
            ("knowledge", &k, format!("knowledge {k}")),
        ]
        .into_iter()
        .filter(|(_, n, _)| n.as_str() != "0")
        .map(|(a, _, words)| (a, words))
        .chain(self.over_cap.as_deref().and_then(largest))
        .collect()
    }
}

/// The over-cap area: its pass takes the largest doc each night, so its words name that one doc.
fn largest(docs: &[String]) -> Option<(&'static str, String)> {
    let mut f = docs.first()?.splitn(4, ' ');
    let (repo, words, past, path) = (f.next()?, f.next()?, f.next()?, f.next()?);
    Some((
        "over-cap",
        format!(
            "docs over cap {}, the largest {path} in {repo} ({words} words, {past} past the paragraph cap)",
            docs.len()
        ),
    ))
}

/// Take every count, writing each baseline file: Err for a count that could not be taken.
pub(super) fn take(n: &Night) -> Result<Counts, String> {
    snap(n, "skills", &["--json"])?;
    snap(n, "docs", &["--docs", "--json"])?;
    renames(n)?;
    // --check exits 1 on any pair and still prints the JSON; one that cannot count exits 2 with no
    // JSON, so it reads FAILED, never "no drift".
    let dups = snap(n, "dups", &["--dups", "--check", "--json"])?;
    stock::scan_and_publish(n);
    let (lessons_kb, chains) = lessons(n)?;
    let knowledge = knowledge(n)?;
    let skills = snap_read(n, "skills");
    let docs = snap_read(n, "docs");
    Ok(Counts {
        skills: human_findings(&skills),
        docs: shown(docs.get("drift")),
        dups: shown(dups.get("pairs")),
        lessons_kb,
        chains,
        knowledge,
        over_cap: std::fs::read_to_string(n.at(stock::DOCS_OVER))
            .ok()
            .map(|t| {
                t.lines()
                    .filter(|l| !l.is_empty())
                    .map(String::from)
                    .collect()
            }),
    })
}

/// skill-drift exits 1 whenever it finds anything; only output that is not valid JSON is a failure.
fn snap(n: &Night, name: &str, args: &[&str]) -> Result<Value, String> {
    let (out, err) = (n.at(&format!("{name}.json")), n.at(&format!("{name}.err")));
    to_files(n.tool("skill-drift").args(args), &out, Some(&err));
    json_file(&out).ok_or_else(|| {
        format!(
            "skill-drift {} gave no JSON ({})",
            args.join(" "),
            err.display()
        )
    })
}

/// A snapshot `snap` already proved holds JSON.
fn snap_read(n: &Night, name: &str) -> Value {
    json_file(&n.at(&format!("{name}.json"))).unwrap_or_default()
}

/// A dead path whose file git renamed is fixed by script in the docs outside the dotfiles checkouts
/// (those need a PR, so the pass edits them: status "repo"); the counts are then taken over the
/// result.
fn renames(n: &Night) -> Result<(), String> {
    let mut cmd = n.tool("docs-renamed-paths");
    if !n.dry {
        cmd.arg("--apply");
    }
    cmd.arg(n.at("skills.json")).arg(n.at("docs.json"));
    let (tsv, err) = (n.at("renames.tsv"), n.at("renames.err"));
    if to_files(&mut cmd, &tsv, Some(&err)) != 0 {
        return Err(format!("docs-renamed-paths failed ({})", err.display()));
    }
    let text = std::fs::read_to_string(&tsv).unwrap_or_default();
    if text.lines().any(|l| l.starts_with("fixed")) {
        snap(n, "skills", &["--json"])?;
        snap(n, "docs", &["--docs", "--json"])?;
    }
    Ok(())
}

/// UNUSED, STALE and PROMOTE are signals for a human, not drift a session can fix, so they do not
/// count. Findings that are not a list count as jq printed them: nothing.
fn human_findings(skills: &Value) -> String {
    match skills.get("findings") {
        Some(Value::Arr(f)) => f
            .iter()
            .filter(|x| {
                !matches!(
                    x.get("type").and_then(Value::as_str),
                    Some("UNUSED" | "STALE" | "PROMOTE")
                )
            })
            .count()
            .to_string(),
        _ => String::new(),
    }
}

/// A value as `jq .` prints it, `null` when missing.
fn shown(v: Option<&Value>) -> String {
    v.map_or_else(|| "null".into(), Value::to_json)
}

/// The lessons: chains archived by script, each file's size, and the open correction chains.
/// Returns the lessons' size in KB and the chain count.
fn lessons(n: &Night) -> Result<(u64, usize), String> {
    let store = fleet_base::env_set("DOCS_CLEANUP_LESSONS")
        .map(PathBuf::from)
        .unwrap_or_else(|| agent_core::store::path("lessons"));
    let shown = store.display();
    // A chain whose target is still in the file is archived by script (the corrector stays, its
    // marker goes), so the chains below are the ones a session has to read: a dangling marker.
    let mut sup = n.tool("lessons");
    sup.arg("supersede");
    if n.dry {
        sup.arg("--dry-run");
    }
    let out = n.at("superseded.txt");
    if to_files(sup.arg(&store), &out, Some(&out)) != 0 {
        return Err(format!(
            "lessons supersede failed on {shown} ({})",
            out.display()
        ));
    }
    let sizes = sizes(&store);
    let tsv: String = sizes.iter().map(|(b, f)| format!("{b}\t{f}\n")).collect();
    let tsvf = n.at("lessons.tsv");
    agent_core::files::report_write(&tsvf, std::fs::write(&tsvf, tsv));
    let kb = sizes.iter().map(|(b, _)| b).sum::<u64>() / 1024;
    // A correction chain (a lesson whose supersedes marker names another, or names a key no lesson
    // carries any more) is drift: pick already hides the named lesson, and the pass folds the two.
    let chains = n.at("chains.tsv");
    if to_files(n.tool("lessons").arg("chains").arg(&store), &chains, None) != 0 {
        return Err(format!("lessons chains failed on {shown}"));
    }
    let text = std::fs::read_to_string(&chains).unwrap_or_default();
    Ok((kb, text.lines().count()))
}

/// Each `*.md` file of `dir` (a dot file aside, as the glob) with its size in bytes, as `sort -rn` orders the lines.
fn sizes(dir: &std::path::Path) -> Vec<(u64, String)> {
    let mut v: Vec<(u64, String)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let meta = std::fs::metadata(e.path()).ok()?;
            (name.ends_with(".md") && !name.starts_with('.') && meta.is_file())
                .then_some((meta.len(), name))
        })
        .collect();
    v.sort_by(|a, b| b.cmp(a));
    v
}

/// Knowledge drift: `notes knowledge lint` over the vault with the retired list, so a page that
/// still names a sold host or a deleted command as live counts beside the registry classes.
fn knowledge(n: &Night) -> Result<Value, String> {
    let (retired, rerr) = (n.at("retired.tsv"), n.at("retired.err"));
    if to_files(&mut n.tool("knowledge-retired"), &retired, Some(&rerr)) != 0 {
        return Err(format!("knowledge-retired failed ({})", rerr.display()));
    }
    let (json, kerr) = (n.at("knowledge.json"), n.at("knowledge.err"));
    let mut lint = std::process::Command::new("notes");
    lint.args(["knowledge", "lint", "--json", "--retired"])
        .arg(&retired);
    to_files(&mut lint, &json, Some(&kerr));
    json_file(&json)
        .and_then(|v| v.get("total").cloned())
        .filter(|t| t.as_f64().is_some())
        .ok_or_else(|| format!("notes knowledge lint gave no JSON ({})", kerr.display()))
}
