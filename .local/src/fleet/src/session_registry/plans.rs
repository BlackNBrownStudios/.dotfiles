//! `plans <topic>`: the plans on a topic, found by their `# ` title, never their file name (147
//! _live plans were named pasted-content-id-..., so `ls | grep ci` found none of the plans a
//! status question was about, 2026-11-28). The title is scored by `lessons pick`, the one word
//! scorer.
//!
//! Cache: `mtime \t path \t title`, one row per plan file, oldest first, less a second copy of a
//! plan that is also in _live (live_plans.rs reads the _live one). The nightly plan-archive runner
//! moves a finished plan to _archive/_live, a level deeper, and it stays a row; rebuilt when a plan, or a plan
//! dir (a plan moved, renamed or deleted), is newer than it. Each machine builds its own, so it
//! lives in ~/.cache, never the synced ~/.agent store: committed there, two hosts rebuilt it and
//! the text merge stopped a store sync for an hour (ar-3439).

use super::reg::{ago, chars, tilde};
use super::Env;
use crate::plans;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

const DAYS: &str = "30"; // mechanism: a month of plans by default
const N: &str = "10"; // mechanism: a screen of plans
const SWEEP_AFTER: Duration = Duration::from_secs(3600); // mechanism: a killed build's temp files outlive any running build
/// The shared words a title needs for a topic of more than three: the preflight passes the whole
/// first prompt, and two words a long prompt shared with a title by chance injected three
/// unrelated plans (2026-12-16).
const MIN_TERMS: &str = "3"; // mechanism: see above

fn dir() -> PathBuf {
    agent_core::paths::cache_home().join("sessions")
}

use crate::mtime;

/// Where the nightly plan-archive runner moves a finished _live plan.
fn archived(store: &Path) -> PathBuf {
    store.join("_archive").join("_live")
}

/// The plan files two levels under `store`, and the archived _live plans a level deeper, and the
/// plan dirs, as `find -maxdepth 2` walks them.
fn walk(store: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut files, mut dirs) = (Vec::new(), vec![store.to_path_buf()]);
    for d in std::fs::read_dir(store).into_iter().flatten().flatten() {
        let p = d.path();
        let Ok(ft) = d.file_type() else { continue };
        if !ft.is_dir() {
            if p.extension().is_some_and(|e| e == "md") {
                dirs.push(p);
            }
            continue;
        }
        dirs.push(p.clone());
        for f in std::fs::read_dir(&p).into_iter().flatten().flatten() {
            let fp = f.path();
            let Ok(ft) = f.file_type() else { continue };
            if ft.is_dir() {
                dirs.push(fp);
            } else if ft.is_file() && fp.extension().is_some_and(|e| e == "md") {
                files.push(fp);
            }
        }
    }
    for f in std::fs::read_dir(archived(store))
        .into_iter()
        .flatten()
        .flatten()
    {
        let fp = f.path();
        if f.file_type().is_ok_and(|t| t.is_file()) && fp.extension().is_some_and(|e| e == "md") {
            files.push(fp);
        }
    }
    (files, dirs)
}

/// The cache, rebuilt first when a plan or plan dir is newer than it.
fn cache(store: &Path) -> PathBuf {
    let file = dir().join("plans.tsv");
    if !store.is_dir() || std::fs::create_dir_all(dir()).is_err() {
        return file;
    }
    let have = std::fs::metadata(&file).is_ok_and(|m| m.len() > 0);
    let stale = match mtime(&file) {
        Some(at) if have => {
            let (files, dirs) = walk(store);
            files
                .iter()
                .chain(&dirs)
                .any(|p| mtime(p).is_some_and(|m| m > at))
        }
        _ => true,
    };
    if stale {
        build(store, &file);
    }
    file
}

/// The plan files that are rows: a _live plan; an archived one unless _live has it too; any other
/// copy of either is not.
fn rows_of<'a>(store: &Path, files: &'a [PathBuf]) -> Vec<&'a PathBuf> {
    let base = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let (current, gone) = (store.join("_live"), archived(store));
    let names_in = |d: &Path| -> HashSet<String> {
        files
            .iter()
            .filter(|p| p.parent() == Some(d))
            .map(|p| base(p))
            .collect()
    };
    let (live, old) = (names_in(&current), names_in(&gone));
    let keep = |p: &Path| match p.parent() {
        Some(d) if d == current => true,
        Some(d) if d == gone => !live.contains(&base(p)),
        _ => !live.contains(&base(p)) && !old.contains(&base(p)),
    };
    files.iter().filter(|p| keep(p)).collect()
}

fn build(store: &Path, file: &Path) {
    // A run killed mid-build leaves its temp files; the next build sweeps any an hour old.
    let now = SystemTime::now();
    for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let old = mtime(&e.path())
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|d| d > SWEEP_AFTER);
        if e.file_name().to_string_lossy().starts_with(".plans") && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
    // The stamp is taken before the walk, so a plan written during it is newer than the cache.
    let stamp = SystemTime::now();
    let (files, _) = walk(store);
    let mut rows: Vec<(i64, String, String)> = rows_of(store, &files)
        .into_iter()
        .filter_map(|p| {
            let path = p.display().to_string();
            let title = plans::heading(&plans::read(&path)?)?;
            let mt = mtime(p)?
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()?
                .as_secs() as i64;
            Some((mt, path, title))
        })
        .collect();
    rows.sort();
    let text: String = rows
        .iter()
        .map(|(m, p, t)| format!("{m}\t{p}\t{t}\n"))
        .collect();
    let tmp = dir().join(format!(".plans.{}", std::process::id()));
    let done = std::fs::write(&tmp, text).is_ok()
        && std::fs::File::options()
            .write(true)
            .open(&tmp)
            .and_then(|f| f.set_modified(stamp))
            .is_ok()
        && std::fs::rename(&tmp, file).is_ok();
    if !done {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn bad(msg: &str) -> i32 {
    eprintln!("sessions plans: {msg}");
    2
}

/// `plans`' options: days (digits), n (above 0), brief, the topic; Err the exit of a bad call.
fn parse(args: &[String]) -> Result<(String, String, bool, String), i32> {
    let (mut days, mut n, mut brief) = (DAYS.to_string(), N.to_string(), false);
    let mut words = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--days" => days = it.next().cloned().unwrap_or_default(),
            "-n" => n = it.next().cloned().unwrap_or_default(),
            "--brief" => brief = true,
            w => words.push(w.to_string()),
        }
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(&days) {
        return Err(bad("--days takes a number"));
    }
    if !digits(&n) || n.parse::<u64>().unwrap_or(0) == 0 {
        return Err(bad("-n takes a number above 0"));
    }
    let q = words.join(" ");
    if q.is_empty() {
        eprintln!("usage: sessions plans [--days N] [-n N] <topic words>");
        return Err(2);
    }
    Ok((days, n, brief, q))
}

/// `plans [--days N] [-n N] [--brief] <topic words>`: the plans whose titles best match, newest
/// first among equals, each with its age, phases done of total, a Results mark and its epic.
/// `--days 0` reads every plan; `--brief` is one line per plan, for the first-prompt preflight.
pub(crate) fn plans(env: &Env, args: &[String]) -> i32 {
    let (days, n, brief, q) = match parse(args) {
        Ok(o) => o,
        Err(rc) => return rc,
    };
    let store = PathBuf::from(crate::planlinks::store());
    let file = cache(&store);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    if text.is_empty() {
        return 0;
    }
    let days: i64 = days.parse().unwrap_or(0);
    let since = if days == 0 {
        0
    } else {
        fleet_base::clock::now() - days * 86_400
    };
    let rows: Vec<&str> = text.lines().collect();
    let Some(picks) = pick(env, &rows, since, &n, &q) else {
        return 1;
    };
    if picks.is_empty() {
        if !brief {
            let window = if days == 0 {
                "all".to_string()
            } else {
                days.to_string()
            };
            eprintln!(
                "No plan title in the last {window} days matched '{q}'.\nTry other words, --days 0 for every plan, or the transcripts: {} search '{q}'",
                Env::recall()
            );
        }
        return 0;
    }
    if !brief {
        println!(
            "{:<5}  {:<6}  {:<7}  {:<8}  TITLE",
            "AGE", "PHASES", "RESULTS", "EPIC"
        );
    }
    for nr in picks {
        let Some(l) = nr.checked_sub(1).and_then(|i| rows.get(i)) else {
            continue;
        };
        let (mt, path, title) = (
            fleet_base::field(l, 0),
            fleet_base::field(l, 1),
            fleet_base::field(l, 2),
        );
        if !Path::new(path).is_file() {
            continue;
        }
        println!("{}", line(path, title, &ago(mt), brief));
    }
    0
}

/// The cache line numbers (from 1) of the `n` titles since `since` that best match `q`, by
/// `lessons pick` over each title as a `## ` lesson tagged with its line. None when the scratch
/// doc cannot be written.
fn pick(env: &Env, rows: &[&str], since: i64, n: &str, q: &str) -> Option<Vec<usize>> {
    // The number is no word to the scorer.
    let doc_text: String = rows
        .iter()
        .enumerate()
        .filter(|(_, l)| fleet_base::field(l, 0).parse::<i64>().unwrap_or(0) >= since)
        .map(|(i, l)| format!("## {} [{}]\n\n", chars(fleet_base::field(l, 2), 160), i + 1))
        .collect();
    let doc = dir().join(format!(".plans-doc.{}", std::process::id()));
    std::fs::write(&doc, doc_text).ok()?;
    let (_, out) = fleet_base::code_and_out(
        Command::new(env.local.join("bin/lessons"))
            .args(["pick", "-n", n, "--matched", "--min-terms", MIN_TERMS])
            .arg(&doc)
            .arg(q)
            .stderr(Stdio::null()),
    );
    let _ = std::fs::remove_file(&doc);
    Some(out.lines().filter_map(pick_nr).collect())
}

/// One plan's row, or its `--brief` line. The brief line reads the epic line only: the full
/// epic read asks notes about an `epic: new` plan, too slow for a hook.
fn line(path: &str, title: &str, age: &str, brief: bool) -> String {
    let [d, t, _] = plans::counts(path);
    let ph = if t == "-" {
        "-".to_string()
    } else {
        format!("{d}/{t}")
    };
    let text = plans::read(path).unwrap_or_default();
    let res = if text.lines().any(|l| l.starts_with("## Results")) {
        "yes"
    } else {
        "-"
    };
    let epic = if brief {
        plans::epic_id(&text)
    } else {
        crate::queue::planfile::epic(&crate::queue::story::Real, path)
            .and_then(|e| e.lines().next().map(str::to_string))
    }
    .unwrap_or_default();
    if brief {
        let epic = if epic.is_empty() {
            String::new()
        } else {
            format!(", epic {epic}")
        };
        format!(
            "- {title} ({age} old, phases {ph}, results {res}{epic}): {}",
            tilde(path)
        )
    } else {
        let epic = if epic.is_empty() { "-" } else { &epic };
        format!(
            "{age:<5}  {ph:<6}  {res:<7}  {epic:<8}  {title}\n{:>35}{}",
            "",
            tilde(path)
        )
    }
}

/// The cache line number a `lessons pick` line ends with (`- <title> [<n>]`).
fn pick_nr(l: &str) -> Option<usize> {
    let body = l.strip_prefix("- ")?.strip_suffix(']')?;
    let (_, n) = body.rsplit_once('[')?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_nr_reads_the_trailing_number() {
        assert_eq!(pick_nr("- Board ledger [12]"), Some(12));
        assert_eq!(pick_nr("- a [b] [3]"), Some(3));
        assert_eq!(pick_nr("- none [x]"), None);
        assert_eq!(pick_nr("## Board [1]"), None);
    }
}
