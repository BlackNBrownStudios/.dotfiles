//! The shared pieces of intake admission (admit.rs) the add and the store ops use: a call's value
//! flag, what an admit step said, the admission log write and where the runner confs live. An add's
//! land step and job gates are decided in its admit step (addsteps.rs).

use super::admit::{self, Said};
use super::cli::EX_NO;
use fleet_base::call::Call;
use fleet_base::clock;
use std::path::{Path, PathBuf};

/// A value flag the wrapper always passes; unset reads empty.
pub(super) fn v<'a>(c: &'a Call, name: &str) -> &'a str {
    c.flag(name).unwrap_or("")
}

pub(super) fn say(s: &Said) -> i32 {
    for l in &s.err {
        eprintln!("{l}");
    }
    if let Some(o) = &s.out {
        println!("{o}");
    }
    s.rc
}

/// One line `[from, project, slug, title, why]` in `log`, which keeps the window of `HELD_DAYS`
/// only; exit 1, the log left as it is, when the log cannot be read. Called under the queue lock:
/// the log is rewritten through a tmp file.
pub(super) fn admission_log(log: &Path, words: [&str; 5]) -> Result<i32, String> {
    let now = clock::now();
    let at = clock::utc_z(now);
    let [from, project, slug, title, why] = words;
    let line = [
        ("at", at.as_str()),
        ("from", from),
        ("project", project),
        ("slug", slug),
        ("title", title),
        ("why", why),
    ];
    let old = match std::fs::read_to_string(log) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            // An unread log is left as it is: rewriting it would drop its window.
            eprintln!("agent-queue: {}: {e}", log.display());
            return Ok(EX_NO);
        }
    };
    let body = admit::log_rewrite(&old, &admit::since(now), &line);
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = log.with_extension("jsonl.tmp");
    std::fs::write(&tmp, body)
        .and_then(|()| std::fs::rename(&tmp, log))
        .map_err(|e| format!("{}: {e}", log.display()))?;
    Ok(0)
}

/// Where the agentctl runner confs live: AGENTCTL_CONF_DIR, else the stowed ones.
pub(crate) fn conf_dir() -> PathBuf {
    match std::env::var_os("AGENTCTL_CONF_DIR") {
        Some(d) if !d.is_empty() => d.into(),
        _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".config/agentctl/agents"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_writes_its_line() {
        let s = fleet_base::test_util::Scratch::new("admitops-log");
        let log = s.0.join("q/admission.jsonl");
        let words = ["human", "p", "a", "-t", "board-only"];
        assert_eq!(admission_log(&log, words), Ok(0));
        assert_eq!(admission_log(&log, words), Ok(0));
        let body = std::fs::read_to_string(&log).unwrap();
        assert_eq!(body.lines().count(), 2);
        assert!(body.contains(r#""title":"-t","why":"board-only"}"#));
        assert_eq!(admit::counts(&body, "2000-01-01T00:00:00Z"), (1, 0));
    }
}
