//! The one move rule (`fleet-forge moved`, origin-repo.sh `repo_moved`): the slug GitHub answers now
//! for a repo that moved (renamed or transferred). Its readers: fleet-bench (the reds hold and the CI
//! ledger's moved map) and session-outcomes (cmd_run_pr_repos), since a record keeps a repo's slug
//! from when it was written and the run ledger and PR store list only the current one.
//!
//! A move is kept under `$XDG_CACHE_HOME/repo-moved` for 30 days, a "not moved" never (the repo's next
//! move would make it wrong). A repo can move again (.dotfiles moved twice on 2026-12-08), so a kept
//! answer is followed a few hops; GitHub's own answer is current, so it ends the walk. `listed`, the
//! lowercased slugs the caller already knows, ends it at the first kept slug it names.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

/// mechanism: a kept move only saves a GitHub call, so one past a month is asked again.
const KEEP: Duration = Duration::from_secs(31 * 86400);

/// A repo moved more than four times keeps the slug of its fourth kept move.
/// mechanism: a bound on following kept moves, as the bash repo_moved it ports stopped at four.
const HOPS: usize = 4;

/// Why there is no move to name: GitHub says it did not move (or has no such repo), or GitHub
/// could not be read and no kept move answers.
#[derive(Debug, PartialEq)]
pub enum NoMove {
    Stayed,
    Unread,
}

fn dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| agent_core::session::home().join(".cache"), PathBuf::from)
        .join("repo-moved")
}

/// Drops each kept move past KEEP, before any read, so an old answer is never followed.
fn purge(dir: &Path) {
    let now = SystemTime::now();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age >= KEEP);
        if old && e.path().is_file() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// `gh api repos/<slug> --jq .full_name`: the name, or gh's output (stdout and stderr) when it fails.
fn ask(slug: &str) -> Result<String, String> {
    let out = crate::output(
        Command::new("gh")
            .args(["api", &format!("repos/{slug}"), "--jq", ".full_name"])
            .stdin(Stdio::null()),
    )
    .map_err(|e| e.to_string())?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim_end().to_string();
    if out.status.success() {
        Ok(text(&out.stdout))
    } else {
        Err(text(&out.stderr) + &text(&out.stdout))
    }
}

/// Keeps `to` as where `key`'s repo went: a temp file renamed over the old, so a reader never sees half.
fn keep(file: &Path, to: &str) {
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let wrote = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&tmp, format!("{to}\n")))
        .and_then(|()| std::fs::rename(&tmp, file));
    if wrote.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// The slug `slug`'s repo answers to now, when it moved.
pub fn repo_moved(slug: &str, listed: &[String]) -> Result<String, NoMove> {
    repo_moved_with(slug, listed, &dir(), &ask)
}

fn repo_moved_with(
    slug: &str,
    listed: &[String],
    dir: &Path,
    ask: &dyn Fn(&str) -> Result<String, String>,
) -> Result<String, NoMove> {
    purge(dir);
    let (mut to, mut moved) = (slug.to_string(), false);
    for hop in 0..HOPS {
        let low = to.to_lowercase();
        if hop > 0 && listed.contains(&low) {
            break;
        }
        let file = dir.join(low.replace('/', "_"));
        if let Some(next) = std::fs::read_to_string(&file)
            .ok()
            .map(|t| t.trim_end_matches('\n').to_string())
            .filter(|t| !t.is_empty())
        {
            (to, moved) = (next, true);
            continue;
        }
        match ask(&to) {
            // a 404 is a repo GitHub does not have, so no move; any other failure is no answer (ar-9067)
            Err(said) if !moved && !said.contains("HTTP 404") => return Err(NoMove::Unread),
            Err(_) => {}
            Ok(next) if next.is_empty() || next.to_lowercase() == low => {}
            Ok(next) => {
                keep(&file, &next);
                (to, moved) = (next, true);
            }
        }
        break;
    }
    if moved && to.to_lowercase() != slug.to_lowercase() {
        Ok(to)
    } else {
        Err(NoMove::Stayed)
    }
}

/// `fleet-forge moved <owner/repo> [listed]`: the slug on stdout; exit 1 not moved, 2 unread. `listed`
/// is a JSON array of lowercased slugs.
pub fn verb(rest: &[String]) -> Option<i32> {
    let (slug, listed) = match rest {
        [s] => (s, Vec::new()),
        [s, l] => (s, listed_of(l)?),
        _ => return None,
    };
    Some(match repo_moved(slug, &listed) {
        Ok(to) => {
            println!("{to}");
            0
        }
        Err(NoMove::Stayed) => 1,
        Err(NoMove::Unread) => 2,
    })
}

fn listed_of(text: &str) -> Option<Vec<String>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    match crate::json::parse(text)? {
        crate::json::Value::Arr(vs) => Some(
            vs.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("moved-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_move_is_kept_and_a_kept_one_is_followed_to_a_listed_slug() {
        let d = tmp("keep");
        let gh = |s: &str| match s {
            "Old/r" => Ok("Mid/r".to_string()),
            _ => Err("HTTP 404".to_string()),
        };
        assert_eq!(repo_moved_with("Old/r", &[], &d, &gh), Ok("Mid/r".into()));
        assert_eq!(std::fs::read_to_string(d.join("old_r")).unwrap(), "Mid/r\n");
        std::fs::write(d.join("mid_r"), "New/r\n").unwrap();
        let none = |_: &str| Err::<String, _>("down".to_string());
        assert_eq!(repo_moved_with("old/r", &[], &d, &none), Ok("New/r".into()));
        assert_eq!(
            repo_moved_with("old/r", &["mid/r".into()], &d, &none),
            Ok("Mid/r".into())
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_404_or_the_same_name_is_no_move_and_another_failure_is_unread() {
        let d = tmp("none");
        let same = |s: &str| Ok(s.to_uppercase());
        assert_eq!(repo_moved_with("a/b", &[], &d, &same), Err(NoMove::Stayed));
        let gone = |_: &str| Err::<String, _>("gh: Not Found (HTTP 404)".to_string());
        assert_eq!(repo_moved_with("a/b", &[], &d, &gone), Err(NoMove::Stayed));
        let down = |_: &str| Err::<String, _>("connection refused".to_string());
        assert_eq!(repo_moved_with("a/b", &[], &d, &down), Err(NoMove::Unread));
        assert!(!d.exists());
    }
}
