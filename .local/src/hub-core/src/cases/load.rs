//! Reading one run's artifacts into rows: a `test-results-*` artifact by its `meta.json`, a bundle or
//! a bats report by its files, and the mass-red rule that makes a run infra.

use super::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::junit::{self, PickRun};

/// The facts of a run every row of it carries.
fn base(run: &PickRun) -> Row {
    Row {
        run: run.id,
        attempt: run.attempt,
        started: run.started,
        event: run.event.clone(),
        branch: run.branch.clone(),
        sha: run.sha.clone(),
        ..Default::default()
    }
}

/// `meta.json`'s value as the text a column holds: a number or a string, empty for null.
fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// The rows of one results file, with how many cases it left out; Err when it is cut short.
fn rows_of(xml: &str, tier: &str, at: &Row) -> Result<(Vec<Row>, usize), String> {
    let suites = junit::parse(xml, tier)?;
    let mut left = 0;
    let mut rows = vec![];
    for s in suites {
        for c in s.cases {
            if !matches!(c.result.as_str(), "passed" | "failed") || c.nunit_label == "Cancelled" {
                left += 1;
                continue;
            }
            rows.push(Row {
                class: s.suite.clone(),
                fullname: if c.fullname.is_empty() {
                    format!("{}.{}", s.suite, c.test)
                } else {
                    c.fullname.clone()
                },
                result: c.result.clone(),
                repeat: c.repeat,
                time: c.time,
                message: Shown::note_lines(
                    &c.failure_log
                        .lines()
                        .next()
                        .unwrap_or("")
                        .chars()
                        .take(MESSAGE_CHARS)
                        .collect::<String>(),
                ),
                ..at.clone()
            });
        }
    }
    Ok((rows, left))
}

/// A bundle run folder's role: several classes ran in one Unity (a batch), or one (solo), the way
/// `suite.sh` names them.
fn bundle_role(rows: &[Row]) -> &'static str {
    let classes: HashSet<&str> = rows.iter().map(|r| r.class.as_str()).collect();
    if classes.len() > 1 {
        "batch"
    } else {
        "solo"
    }
}

/// A run's classes that failed and its classes: a class failed when its solo run failed, else, with
/// no solo run, when its batch did (`suite.sh`'s summary calls a batch red a solo run cleared a pass).
pub(crate) fn class_share(rows: &[Row]) -> (usize, usize) {
    let by = class_reds(rows);
    (by.values().filter(|red| **red).count(), by.len())
}

/// Each (tier, class) a run ran, and whether it failed by `class_share`'s rule.
pub(crate) fn class_reds(rows: &[Row]) -> HashMap<(&str, &str), bool> {
    // (tier, class) -> (a solo run failed it, a solo run exists, a batch failed it); only Unity
    // results count: a bats file is not a class, and the share rule is the playground's
    let mut by: HashMap<(&str, &str), (bool, bool, bool)> = HashMap::new();
    for r in rows.iter().filter(|r| r.source != "report") {
        let e = by.entry((r.tier.as_str(), r.class.as_str())).or_default();
        let failed = r.result == "failed";
        if r.role == "batch" {
            e.2 |= failed;
        } else {
            e.0 |= failed;
            e.1 = true;
        }
    }
    by.into_iter()
        .map(|(k, (solo_failed, solo, batch_failed))| {
            (k, if solo { solo_failed } else { batch_failed })
        })
        .collect()
}

/// Reads the artifacts in `dir` (one folder per artifact, as `junit::fetched` leaves them) into
/// `run`'s rows. `bundle` allows an artifact with no `meta.json` that holds `results.xml` files
/// (the back-fill of runs from before `meta.json`); otherwise such an artifact is refused.
pub fn load_run(dir: &Path, run: &PickRun, bundle: bool) -> Outcome {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Outcome::Refused(format!("{}: unreadable", dir.display()));
    };
    let mut arts: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    arts.sort();
    if arts.is_empty() {
        return Outcome::None;
    }
    let globs: Vec<&str> = run.artifacts.iter().map(String::as_str).collect();
    let globs = if globs.is_empty() {
        vec![project_map::DEFAULT_TEST_ARTIFACTS]
    } else {
        globs
    };
    let mut rows = vec![];
    let mut left = Left::default();
    for art in arts {
        if let Err(e) = load::artifact_rows(&art, run, bundle, &globs, &mut rows, &mut left) {
            return Outcome::Refused(e);
        }
    }
    loaded_run(rows, left)
}

fn loaded_run(rows: Vec<Row>, left: Left) -> Outcome {
    if rows.is_empty() && left == Left::default() {
        return Outcome::None;
    }
    let (failed, classes) = class_share(&rows);
    if classes >= MIN_CLASSES_FOR_SHARE && failed as f64 / classes as f64 > MASS_RED_SHARE {
        return Outcome::Infra(format!(
            "{failed} of {classes} classes failed ({:.0}%, over {:.0}%)",
            100.0 * failed as f64 / classes as f64,
            100.0 * MASS_RED_SHARE
        ));
    }
    Outcome::Rows(rows, left)
}

/// The rows of a `test-results-*` artifact: each run in its `meta.json`, in the order it ran.
fn from_meta(art: &Path, meta_path: &Path, at: &Row, left: &mut Left) -> Result<Vec<Row>, String> {
    let meta: Value = std::fs::read_to_string(meta_path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| format!("meta.json: {e}")))?;
    let sha = text(meta.get("sha"));
    if sha.is_empty() {
        return Err("meta.json names no tested commit".into());
    }
    let mut out = vec![];
    for r in meta
        .get("runs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let dir = text(r.get("dir"));
        if dir.is_empty() || dir.contains(['/', '\\']) || dir == ".." {
            return Err(format!("meta.json run folder {dir:?} is not a folder name"));
        }
        let tier = match text(meta.get("tier")) {
            t if t.is_empty() => at.tier.clone(),
            t => t,
        };
        let row = Row {
            sha: sha.clone(),
            lane: text(meta.get("lane")),
            tier: tier.clone(),
            shard: text(meta.get("shard")),
            frame_ms: text(meta.get("frame_ms")),
            host: text(meta.get("host")),
            dir: dir.clone(),
            role: text(r.get("role")),
            seed: text(r.get("seed")),
            source: "results".into(),
            ..at.clone()
        };
        match std::fs::read_to_string(art.join(&dir).join("results.xml"))
            .map_err(|e| e.to_string())
            .and_then(|x| rows_of(&x, &tier, &row))
        {
            Ok((rows, l)) => {
                left.cases += l;
                out.extend(rows);
            }
            Err(_) => left.files += 1,
        }
    }
    Ok(out)
}

pub(super) fn artifact_rows(
    art: &Path,
    run: &PickRun,
    bundle: bool,
    globs: &[&str],
    rows: &mut Vec<Row>,
    left: &mut Left,
) -> Result<(), String> {
    let name = art
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let tier = junit::tier_of(&name, globs);
    let meta_path = art.join("meta.json");
    let at = Row {
        tier: tier.clone(),
        ..base(run)
    };
    if meta_path.is_file() {
        match from_meta(art, &meta_path, &at, left) {
            Ok(r) => rows.extend(r),
            Err(e) => return Err(format!("{name}: {e}")),
        }
        return Ok(());
    }
    let mut files = vec![];
    junit::reports(art, 3, &mut files);
    if files.is_empty() {
        return Ok(());
    }
    let nunit = files
        .iter()
        .any(|f| f.file_name().is_some_and(|n| n == "results.xml"));
    if nunit && !bundle {
        return Err(format!(
            "{name}: Unity results with no meta.json, so no tested commit to key them on"
        ));
    }
    report_rows(files, nunit, &tier, &at, rows, left);
    Ok(())
}

fn report_rows(
    files: Vec<PathBuf>,
    nunit: bool,
    tier: &str,
    at: &Row,
    rows: &mut Vec<Row>,
    left: &mut Left,
) {
    for f in files {
        let dirname = f
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let tier = match dirname.rsplit('-').next() {
            Some("PlayMode") if nunit => "playmode".to_string(),
            Some("EditMode") if nunit => "editmode".to_string(),
            _ => tier.to_string(),
        };
        let at = Row {
            tier,
            dir: dirname,
            source: if nunit { "bundle" } else { "report" }.into(),
            ..at.clone()
        };
        match std::fs::read_to_string(&f)
            .map_err(|e| e.to_string())
            .and_then(|x| rows_of(&x, &at.tier, &at))
        {
            Ok((mut r, l)) => {
                left.cases += l;
                if nunit {
                    let role = bundle_role(&r);
                    r.iter_mut().for_each(|x| x.role = role.into());
                }
                rows.extend(r);
            }
            Err(_) => left.files += 1,
        }
    }
}
