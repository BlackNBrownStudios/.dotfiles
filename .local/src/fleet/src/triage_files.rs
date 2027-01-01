//! What fleet-bench and fleet-dispatch both read of fleet-triage's work, in a module below both
//! (tests/lint.sh rule 18): the triage settings, the route table (`TRIAGE_ROUTES`) and the files a
//! triage pass rewrites. bench/routes.rs re-exports the table and the settings for its callers.

use fleet_base::ere::Ere;
use std::path::Path;
use std::time::SystemTime;

/// `IFS=$'\t' read -r` into `n` fields: tab is IFS whitespace, so a run of tabs is one separator and
/// leading and trailing tabs go; the last field takes the rest of the line.
pub fn tab_read(line: &str, n: usize) -> Vec<String> {
    let mut rest = line.trim_start_matches('\t');
    let mut out = Vec::with_capacity(n);
    while out.len() + 1 < n {
        match rest.find('\t') {
            Some(i) => {
                out.push(rest[..i].to_string());
                rest = rest[i..].trim_start_matches('\t');
            }
            None => {
                out.push(rest.to_string());
                rest = "";
            }
        }
    }
    out.push(rest.trim_end_matches('\t').to_string());
    out
}

/// One route table line: `ERE TAB route TAB skill TAB fix TAB tags`.
pub struct Line {
    pub re: String,
    pub(crate) ere: Ere,
    pub route: String,
    pub skill: String,
    pub fix: String,
    pub tags: String,
}

/// The route table's lines as triage_line reads them: only newline-ended lines (`while read`),
/// none with an empty or `#` ERE or an empty fix. An unreadable table has none.
pub fn table_of(path: &str) -> Vec<Line> {
    read_table(path).unwrap_or_default()
}

/// table_of of the table `routes` names, else TRIAGE_ROUTES (this process's environment, else its
/// default).
pub fn table_at(routes: Option<&str>) -> Result<Vec<Line>, String> {
    match routes {
        Some(p) => Ok(table_of(p)),
        None => Ok(table_of(&setting("TRIAGE_ROUTES", &process_env)?)),
    }
}

/// table_of, or why the table cannot be read (fleet-triage's `[ -r "$TRIAGE_ROUTES" ]`).
pub fn read_table(path: &str) -> Result<Vec<Line>, String> {
    let b = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let text = String::from_utf8_lossy(&b);
    let lines: Vec<&str> = match text.rfind('\n') {
        Some(i) => text[..i].split('\n').collect(),
        None => Vec::new(),
    };
    Ok(lines
        .iter()
        .filter_map(|l| {
            let f = tab_read(l, 5);
            if f[0].is_empty() || f[0].starts_with('#') || f[3].is_empty() {
                return None;
            }
            Some(Line {
                ere: Ere::new(&f[0]),
                re: f[0].clone(),
                route: f[1].clone(),
                skill: f[2].clone(),
                fix: f[3].clone(),
                tags: f[4].clone(),
            })
        })
        .collect())
}

/// triage_line: the route of the table's first line matching `text`.
pub fn route_of<'a>(table: &'a [Line], text: &str) -> Option<&'a str> {
    let line = table.iter().find(|l| l.ere.is_match(text));
    line.map(|l| l.route.as_str())
}

/// triage_line over many texts: `<route> TAB <text>` for each non-empty line of `texts` the
/// table's first matching line routes, else `<unrouted> TAB <text>` when one is given (routed_titles
/// leaves an unrouted title out, triage_queued_rows reads it as route `-`).
pub fn routed(table: &[Line], texts: &str, unrouted: Option<&str>) -> String {
    let mut out = String::new();
    for t in texts.split('\n').filter(|t| !t.is_empty()) {
        if let Some(r) = route_of(table, t).or(unrouted) {
            out.push_str(&format!("{r}\t{t}\n"));
        }
    }
    out
}

/// The triage settings and their defaults, the one home of both: fleet-bench evals them from
/// `store triage-settings` and hub-core reads them through Ctx::from_env. A default holds no shell
/// character but a leading `$HOME/`.
pub const SETTINGS: [(&str, &str); 11] = [
    ("TRIAGE_ROUTES", "$HOME/.config/agentctl/triage-routes"), // where each red goes; the format is in the file
    ("TRIAGE_WATCH_STATE", "$HOME/.local/state/watch-companion"), // Sentinel's <watch>.state, .since and .out
    ("BENCH_SKILLS_DIR", "$HOME/.claude/skills"), // a slash command is a skill when <dir>/<name>/SKILL.md exists
    ("TRIAGE_SYSTEM_SKILLS", "6"), // skills of a watch's system named in its red item, at most
    ("TRIAGE_ALERT_WATCH", "alertmanager-fleet"), // the aggregate watch whose evidence is one firing alert a line
    // seconds between two readings of the alert watch that count as two (settle.rs). measured: the 4 days to
    // 2026-12-22, HomeMetricsMissing fires up to 7m after the first alert it hides clears; the watch reads every 5m
    ("TRIAGE_ALERT_SETTLE", "720"),
    // alerts (space-separated) that say others' series are gone: no alert row closes while one fires
    ("TRIAGE_ALERT_BLIND", "HomeMetricsMissing"),
    // seconds after a reading that could not tell before an alert row may close: an alert whose series came back
    // needs its rule's `for:` to fire again. measured: 330 of home-config's 338 rules wait 70m or less (2026-12-22)
    ("TRIAGE_ALERT_BLIND_HOLD", "5400"),
    // seconds a cleared cause stays clear before triage closes its check(alert) or check(watch) row (settle.rs,
    // fleet-triage's retire (src/triage/retire.rs)). measured: 69 of 169 machine-row reopens 12-16..12-23 came under 60m after the close (ar-11671)
    ("TRIAGE_CLEAR_HOLD", "3600"),
    // the last readings of the alert watch (settle.rs)
    (
        "TRIAGE_ALERT_SEEN_FILE",
        "$HOME/.local/state/agentctl/triage-alert-seen",
    ),
    ("BENCH_NOTES_CMD", "notes"), // the notes CLI the owned-row feed reads (routes/coverage.rs)
];

/// fleet-bench's `: "${NAME:=default}"` lines for SETTINGS, to eval.
pub fn settings_sh() -> String {
    SETTINGS
        .iter()
        .map(|(k, v)| format!(": \"${{{k}:={v}}}\"\n"))
        .collect()
}

/// This process's environment, as the `var` that setting and Ctx::from_env read.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// `var(name)` when set and not empty, as bash's `${NAME:-...}` reads it.
pub(crate) fn nonempty(var: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    var(name).filter(|v| !v.is_empty())
}

/// A setting as bash's `${NAME:-default}` reads it: `var(NAME)` when set and not empty, else its
/// SETTINGS default with `$HOME` from `var`.
pub fn setting(name: &str, var: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    if let Some(v) = nonempty(var, name) {
        return Ok(v);
    }
    let d = SETTINGS
        .iter()
        .find(|(k, _)| *k == name)
        .map(|(_, d)| *d)
        .ok_or_else(|| format!("{name} is no triage setting"))?;
    match d.strip_prefix("$HOME/") {
        None => Ok(d.into()),
        Some(rest) => match nonempty(var, "HOME") {
            Some(h) => Ok(format!("{h}/{rest}")),
            None => Err(format!("{name} is unset and HOME is not set")),
        },
    }
}

/// Minutes a triage file stays evidence.
// mechanism: four fleet-dispatch passes (*:12/15) with no triage rewrite mean triage stopped
pub const SPENT_STALE_MIN: u64 = 60;

/// A file a triage pass rewrites, when one wrote it in the last `stale_min` minutes and it reads.
pub fn fresh(file: &Path, stale_min: u64, now: SystemTime) -> Option<Vec<u8>> {
    let fresh = std::fs::metadata(file)
        .and_then(|m| m.modified())
        .is_ok_and(|t| now.duration_since(t).map_or(0, |d| d.as_secs()) < stale_min * 60);
    fresh.then(|| std::fs::read(file).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_triage_file_is_evidence_until_it_is_stale() {
        let f = std::env::temp_dir().join(format!("triage-fresh-{}", std::process::id()));
        std::fs::write(&f, "x").unwrap();
        let wrote = std::fs::metadata(&f).unwrap().modified().unwrap();
        let at = |secs: u64| fresh(&f, 60, wrote + Duration::from_secs(secs));
        assert_eq!(at(3599).as_deref(), Some(&b"x"[..]));
        assert_eq!(at(3600), None);
        std::fs::remove_file(&f).unwrap();
        // no file is no evidence, not an error
        assert_eq!(at(0), None);
    }
}
