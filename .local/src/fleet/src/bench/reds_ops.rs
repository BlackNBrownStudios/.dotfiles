//! The `triage-routed` and `watch-uncovered` store ops: the flags of the tests' and
//! sentinel-watch.sh's calls read into routes.rs and watch.rs, and their text printed. Each reads its flags before stdin,
//! so a wrong call fails at once. What is red now and the cleanup holds are native
//! (bench/native/reds).
//!
//! - `triage-routed [--routes FILE] [--unrouted R]`: `<route> TAB <text>` for each text on stdin, one
//!   a line, the first FILE line whose ERE matches routes, else R, else none; no FILE is the
//!   TRIAGE_ROUTES setting.
//! - `watch-uncovered STATE_DIR W --quarantine DIR`: each red line no quarantine cover has (watch.rs).

use super::cli::{flags_only, known_flags, print, text_of, Fail};
use super::{routes, triage, watch};
use fleet_base::call::{need, Call};
use std::path::Path;

/// Runs one of triage.rs's or watch.rs's ops; false for any other op.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        // by name: watch-fault is routes.rs's
        "triage-routed" => triage_op(c)?,
        "watch-uncovered" => watch_uncovered(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn watch_uncovered(c: &Call) -> Result<(), Fail> {
    known_flags(c, &["--quarantine"])?;
    let [state, name] = c.words.as_slice() else {
        return Err(Fail::Usage("watch-uncovered takes STATE_DIR W".into()));
    };
    let lines = watch::uncovered(need(c, "--quarantine")?, state, name);
    print(&lines.iter().map(|l| format!("{l}\n")).collect::<String>())
}

/// Replace a triage pass's since file whole (a temp file renamed over it), so a reader never sees half.
pub fn keep_since(file: &str, text: &str) -> std::io::Result<()> {
    if let Some(dir) = Path::new(file).parent() {
        std::fs::create_dir_all(dir)?;
    }
    agent_core::files::replace(Path::new(file), text)
}

/// A row for each red item with no state on this machine (triage.rs red_rows), each dated from
/// `file` (red_since). `keep` rewrites the file; only a missing file reads empty, and one it could
/// not read is not rewritten: rewriting it would restart every red.
pub fn red_rows(
    items: &str,
    state: &Path,
    confs: &Path,
    file: &str,
    now: i64,
    gap: i64,
    keep: bool,
) -> String {
    let (prior, keep) = match std::fs::read_to_string(file) {
        Ok(t) => (t, keep),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), keep),
        Err(e) => {
            super::routes::say(&format!("red-rows: cannot read {file}: {e}"));
            (String::new(), false)
        }
    };
    let (text, since) = triage::red_since(&prior, items, now, gap);
    if keep {
        if let Err(e) = keep_since(file, &text) {
            // the rows still go out; the next pass dates its reds from then
            super::routes::say(&format!("red-rows: cannot write {file}: {e}"));
        }
    }
    triage::red_rows(items, state, confs, &since)
}

fn triage_op(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--routes", "--unrouted"])?;
    let table = routes::table_at(c.flag("--routes"))?;
    print(&routes::routed(
        &table,
        &text_of(None)?,
        c.flag("--unrouted"),
    ))
}

#[cfg(test)]
mod tests {
    use super::super::cli::{run, EX_USAGE};

    fn run_args(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn watch_uncovered_refuses_a_call_without_the_watch() {
        assert_eq!(run_args(&["watch-uncovered", "/st"]), EX_USAGE);
    }
}
