//! Judging one Check cell, the evidence a human attests from, and the report line.

use super::docs::{kind_of, predicate, Kind};
use super::Ctx;
use std::process::{Command, Stdio};

const PRELUDE: &str = include_str!("prelude.sh");

impl Ctx {
    /// PASS, FAIL, HUMAN or TODO for one Check cell. A predicate runs in bash (prelude.sh) from the
    /// check dir, its output dropped; `stage` is STAGE in its environment.
    pub(super) fn judge(&self, check: &str, stage: &str) -> &'static str {
        match kind_of(check) {
            Kind::Human => "HUMAN",
            Kind::NotYet => "TODO",
            Kind::Predicate => {
                if self.run_predicate(predicate(check).unwrap_or(""), stage) {
                    "PASS"
                } else {
                    "FAIL"
                }
            }
        }
    }

    fn run_predicate(&self, pred: &str, stage: &str) -> bool {
        let local = crate::front::local().ok();
        let at = |rel: &str| {
            local
                .as_ref()
                .map(|l| l.join(rel).to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let feed = crate::env_set("LAB_FEED_LIB").unwrap_or_else(|| at("lib/lab-feed.sh"));
        crate::status(
            Command::new("bash")
                .args(["-c", PRELUDE])
                .env_remove("BASH_ENV")
                .envs([
                    ("NAME", self.a.name.as_str()),
                    ("TYPE", &self.typ),
                    ("REPO", &self.repo),
                    ("ROOT", &self.root),
                    ("LAB", &self.lab),
                    ("STAGE", stage),
                    ("DOC_REF", &self.doc_ref),
                    ("DOC_SUB", &self.doc_sub),
                    ("PSC_DIR", &self.check_dir),
                    ("PSC_PRED", pred),
                    ("PSC_LAB_FEED_LIB", &feed),
                    (
                        "PSC_BUDGET_CONF",
                        &at("../.config/context-budget/budget.conf"),
                    ),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )
        .is_ok_and(|s| s.success())
    }
}

/// The evidence records under `<lab>/docs/evidence/`: each file's `Stage:` and `Requirement:` values.
pub(super) struct Evidence(Vec<(String, Vec<String>, Vec<String>)>);

impl Evidence {
    pub(super) fn load(lab: &str) -> Evidence {
        if lab.is_empty() {
            return Evidence(Vec::new());
        }
        let mut files: Vec<_> = std::fs::read_dir(format!("{lab}/docs/evidence"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                !n.starts_with('.') && n.ends_with(".md") && p.is_file()
            })
            .collect();
        files.sort();
        Evidence(
            files
                .into_iter()
                .map(|p| {
                    let t = String::from_utf8_lossy(&std::fs::read(&p).unwrap_or_default())
                        .into_owned();
                    let vals = |k: &str| {
                        t.lines()
                            .filter_map(|l| l.strip_prefix(k))
                            .map(str::to_string)
                            .collect()
                    };
                    (
                        p.to_string_lossy().into_owned(),
                        vals("Stage: "),
                        vals("Requirement: "),
                    )
                })
                .collect(),
        )
    }

    /// The files naming one HUMAN or TODO row: a `Stage: <stage>` line and a `Requirement: <text>`
    /// line holding the row's Requirement cell exactly, as a not_applicable mark names its criterion,
    /// so a reworded row drops its link until the record is updated.
    pub(super) fn of(&self, stage: &str, req: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|(_, s, r)| s.iter().any(|v| v == stage) && r.iter().any(|v| v == req))
            .map(|(f, _, _)| f.clone())
            .collect()
    }
}

/// What follows a row's text: an N/A row's reason and end, or a HUMAN or TODO row's evidence.
pub(super) enum Extra<'a> {
    None,
    Na(&'a str, &'a str),
    Evidence(&'a [String]),
}

/// One report line; a TODO names what checks it today, an N/A the project's reason and the change
/// that ends it. The tag column is a stage (`w` 5) or a system id (10).
pub(super) fn line(w: usize, r: &str, tag: &str, text: &str, check: &str, extra: &Extra) -> String {
    let home = crate::var("HOME");
    let ev = match (r, extra) {
        ("HUMAN" | "TODO", Extra::Evidence(files)) if !files.is_empty() => {
            let list = files.join(", ");
            let list = if home.is_empty() {
                list
            } else {
                list.replace(&home, "~")
            };
            format!(" (evidence: {list})")
        }
        _ => String::new(),
    };
    match (r, extra) {
        ("TODO", _) => format!("{r:<5} {tag:<w$}  {text} ({check}){ev}"),
        ("N/A", Extra::Na(why, until)) => {
            format!("{r:<5} {tag:<w$}  {text} (not applicable: {why}; until: {until})")
        }
        _ => format!("{r:<5} {tag:<w$}  {text}{ev}"),
    }
}
