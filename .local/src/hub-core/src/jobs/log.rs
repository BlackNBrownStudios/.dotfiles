//! Reads one run's log from a `LogRef`. A reference can come back from a browser, so every
//! field is checked against its own narrow shape before it becomes a path or an argument.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Command;

use super::{LogRef, Paths};
use fleet_tools::rotated::Output;

/// The most of a log returned at once: its tail, which is where a failure is.
pub const LOG_TAIL_BYTES: u64 = 256 * 1024;

/// The shape both name checks share: 1 to 128 of `extra` and ASCII alphanumerics, never leading
/// with `-` (it would read as a flag to `gh`).
fn name_chars(s: &str, extra: &[u8]) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

/// A runner name or a GitHub owner: no leading dot, since a runner name is a file name.
fn safe_name(s: &str) -> bool {
    name_chars(s, b"@._-") && !s.starts_with('.')
}

/// A GitHub repo name: unlike a runner name it may start with a dot (`.dotfiles`), so only `.` and
/// `..` are refused.
fn repo_name(s: &str) -> bool {
    name_chars(s, b"._-") && s != "." && s != ".."
}

/// Bytes `from..to` of a file (to the end when `to` is None), at most the last
/// `LOG_TAIL_BYTES` of that range.
fn slice(path: &Path, from: u64, to: Option<u64>) -> Result<String, String> {
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let end = to.unwrap_or(len).min(len);
    if from > len {
        return Ok(format!(
            "(rotated away: this run's output was at bytes {from}.. of a file now {len} long)\n"
        ));
    }
    let start = from.max(end.saturating_sub(LOG_TAIL_BYTES));
    let mut buf = vec![0; (end.saturating_sub(start)) as usize];
    f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    let mut s = String::from_utf8_lossy(&buf).into_owned();
    if start > from {
        s.insert_str(0, &format!("(first {} bytes not shown)\n", start - from));
    }
    Ok(s)
}

/// The bytes `from..to` a finished run wrote, from the live log or the rotation that holds them, at most the
/// last `LOG_TAIL_BYTES`.
fn ran_slice(path: &Path, (from, to): (u64, u64), ran: (i64, i64)) -> String {
    let start = from.max(to.saturating_sub(LOG_TAIL_BYTES));
    let Some(bytes) = Output::of(path).range((start, to), ran) else {
        return format!("(rotated away: no log still holds this run's bytes {from}..{to})\n");
    };
    let text = String::from_utf8_lossy(&bytes);
    if start > from {
        return format!("(first {} bytes not shown)\n{text}", start - from);
    }
    text.into_owned()
}

fn tail_file(path: &Path) -> Result<String, String> {
    slice(path, 0, None)
}

pub(crate) fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let out =
        fleet_base::output(Command::new(cmd).args(args)).map_err(|e| format!("{cmd}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{cmd}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A GitHub Actions URL as (owner/repo, run id, job id).
pub(super) fn parse_gh(url: &str) -> Option<(String, u64, Option<u64>)> {
    let rest = url.strip_prefix("https://github.com/")?;
    let p: Vec<&str> = rest.split('/').collect();
    if p.len() < 5 || p[2] != "actions" || p[3] != "runs" || !safe_name(p[0]) || !repo_name(p[1]) {
        return None;
    }
    let run = p[4].parse().ok()?;
    let job = match (p.get(5), p.get(6)) {
        (Some(&"job"), Some(j)) => Some(j.parse().ok()?),
        (None, _) => None,
        _ => return None,
    };
    Some((format!("{}/{}", p[0], p[1]), run, job))
}

fn gh_log(paths: &Paths, url: &str, done: bool) -> Result<String, String> {
    let (repo, id, job) = parse_gh(url).ok_or("not a GitHub Actions run URL")?;
    if !done {
        return Ok(format!(
            "GitHub serves a log once the job ends. Live: {url}\n"
        ));
    }
    // A finished run's log never changes, so it is fetched once: the API budget is shared.
    let dir = paths.cache.join("gh");
    let file = dir.join(format!(
        "{}-{id}{}.log",
        repo.replace('/', "_"),
        job.map(|j| format!("-{j}")).unwrap_or_default()
    ));
    if file.exists() {
        return tail_file(&file);
    }
    let id_s = id.to_string();
    let job_s = job.map(|j| j.to_string());
    let mut args = vec!["run", "view", &id_s, "-R", &repo];
    if let Some(j) = &job_s {
        args.extend(["--job", j]);
    }
    // The failed steps when there are any, else the whole log: one call either way when it failed.
    let mut text = run("gh", &[&args[..], &["--log-failed"]].concat())?;
    if text.trim().is_empty() {
        text = run("gh", &[&args[..], &["--log"]].concat())?;
    }
    let tail = tail_text(&text);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(&file, tail).map_err(|e| e.to_string())?;
    Ok(tail.to_string())
}

/// The last `LOG_TAIL_BYTES` of a log, cut at a char boundary.
fn tail_text(text: &str) -> &str {
    let keep = text.len().saturating_sub(LOG_TAIL_BYTES as usize);
    let keep = (keep..text.len())
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(text.len());
    &text[keep..]
}

/// A Forgejo job's log, read through `schedules-sync job-log` (the one Forgejo client: it holds the
/// host, the request timeout and the answer for a repo whose pages need a login). `repo` comes from
/// a browser, so it is `owner/name` in GitHub's shape, never anything else.
fn forgejo_log(repo: &str, run_id: u64, job: u64) -> Result<String, String> {
    match repo.split_once('/') {
        Some((o, n)) if safe_name(o) && repo_name(n) => {
            let (r, j) = (run_id.to_string(), job.to_string());
            run(
                "schedules-sync",
                &["job-log", repo, "--run", &r, "--job", &j],
            )
            .map(|text| tail_text(&text).to_string())
        }
        _ => Err("not a Forgejo repo".into()),
    }
}

/// The log behind a job row, as text.
pub fn read_log(paths: &Paths, r: &LogRef) -> Result<String, String> {
    match r {
        LogRef::Runner {
            name,
            out,
            err,
            ran,
        } => {
            if !safe_name(name) {
                return Err("bad runner name".into());
            }
            let read = |log: &str, (from, to): (u64, Option<u64>)| {
                let path = paths.agentctl.join(format!("{name}.{log}.log"));
                match (to, *ran) {
                    (Some(to), Some(ran)) => Ok(ran_slice(&path, (from, to), ran)),
                    _ => slice(&path, from, to),
                }
            };
            let (o, e) = (read("stdout", *out)?, read("stderr", *err)?);
            Ok(match (o.is_empty(), e.is_empty()) {
                (true, true) => "(this run wrote nothing)\n".into(),
                (false, true) => o,
                _ => format!("{o}\n--- stderr ---\n{e}"),
            })
        }
        LogRef::Journal { invocation } => {
            if invocation.len() != 32 || !invocation.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("bad invocation id".into());
            }
            let text = run(
                "journalctl",
                &[
                    "--user",
                    "-q",
                    "--no-pager",
                    "-o",
                    "short-iso",
                    "-n",
                    "2000",
                    &format!("_SYSTEMD_INVOCATION_ID={invocation}"),
                ],
            )?;
            Ok(if text.is_empty() {
                "(this run wrote nothing to the journal, or it has rotated away)\n".into()
            } else {
                text
            })
        }
        LogRef::Gh { url, done } => gh_log(paths, url, *done),
        LogRef::Forgejo { repo, run, job } => forgejo_log(repo, *run, *job),
        LogRef::K8s { ns, job, from, to } => super::loki::job_log(ns, job, *from, *to),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(dir: &Path) -> Paths {
        Paths {
            agentctl: dir.to_path_buf(),
            unity_runs: dir.join("runs.tsv"),
            test_runs: dir.join("test-runs.tsv"),
            test_live: dir.join("test-live"),
            cache: dir.join("cache"),
            builds: crate::builds::Paths::from_env(),
        }
    }

    #[test]
    fn a_runner_log_is_its_own_byte_range() {
        let d = std::env::temp_dir().join(format!("hub-log-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("r.stdout.log"), "old run\nthis run\n").unwrap();
        let p = paths(&d);
        let got = read_log(
            &p,
            &LogRef::Runner {
                name: "r".into(),
                out: (8, Some(17)),
                err: (0, Some(0)),
                ran: None,
            },
        );
        let live = read_log(
            &p,
            &LogRef::Runner {
                name: "r".into(),
                out: (8, None),
                err: (0, None),
                ran: None,
            },
        );
        let rotated = read_log(
            &p,
            &LogRef::Runner {
                name: "r".into(),
                out: (900, Some(950)),
                err: (0, Some(0)),
                ran: None,
            },
        );
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(got.unwrap(), "this run\n");
        assert_eq!(live.unwrap(), "this run\n");
        assert!(rotated.unwrap().starts_with("(rotated away"));
    }

    #[test]
    fn a_finished_run_s_log_is_read_from_the_rotation_that_holds_it() {
        let d = std::env::temp_dir().join(format!("hub-log-rotated-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("r.stdout.log.1"), "old run\nthis run\n").unwrap();
        std::fs::write(d.join("r.stdout.log"), "a later run that is longer\n").unwrap();
        let p = paths(&d);
        let read = |out| {
            let r = LogRef::Runner {
                name: "r".into(),
                out,
                err: (0, Some(0)),
                ran: Some((1, 2)),
            };
            read_log(&p, &r).unwrap()
        };
        let (got, gone) = (read((8, Some(17))), read((900, Some(950))));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(got, "this run\n");
        assert!(gone.starts_with("(rotated away"), "{gone}");
    }

    #[test]
    fn a_reference_from_outside_cannot_name_another_file() {
        let p = paths(Path::new("/nonexistent"));
        for name in ["../../etc/passwd", "a/b", ".hidden", ""] {
            let r = LogRef::Runner {
                name: name.into(),
                out: (0, None),
                err: (0, None),
                ran: None,
            };
            assert!(read_log(&p, &r).is_err(), "{name}");
        }
        assert!(read_log(
            &p,
            &LogRef::Journal {
                invocation: "x; rm -rf ~".into()
            }
        )
        .is_err());
        assert!(read_log(
            &p,
            &LogRef::Gh {
                url: "https://evil.example/actions/runs/1".into(),
                done: true
            }
        )
        .is_err());
    }

    #[test]
    fn a_forgejo_reference_from_outside_names_only_a_repo() {
        let p = paths(Path::new("/nonexistent"));
        for repo in [
            "../x/y",
            "o/..",
            "o",
            "o/r/extra",
            "-o/r",
            "o/-r",
            "",
            "o r/x",
        ] {
            let r = LogRef::Forgejo {
                repo: repo.into(),
                run: 1,
                job: 0,
            };
            assert_eq!(
                read_log(&p, &r).unwrap_err(),
                "not a Forgejo repo",
                "{repo}"
            );
        }
    }

    #[test]
    fn a_long_log_keeps_its_tail_whole_chars_only() {
        let long = "é".repeat(LOG_TAIL_BYTES as usize);
        let t = tail_text(&long);
        assert!(t.len() <= LOG_TAIL_BYTES as usize && t.len() > LOG_TAIL_BYTES as usize - 2);
        assert_eq!(tail_text("short\n"), "short\n");
    }

    #[test]
    fn gh_urls_parse_to_repo_run_and_job() {
        assert_eq!(
            parse_gh("https://github.com/O/r/actions/runs/12"),
            Some(("O/r".into(), 12, None))
        );
        assert_eq!(
            parse_gh("https://github.com/O/r/actions/runs/12/job/34"),
            Some(("O/r".into(), 12, Some(34)))
        );
        assert_eq!(
            parse_gh("https://github.com/O/r/actions/runs/12/attempts/2"),
            None
        );
        assert_eq!(parse_gh("https://github.com/O/r/pull/12"), None);
        // GitHub repo names may start with a dot (.dotfiles); only `.` and `..` are refused.
        assert_eq!(
            parse_gh("https://github.com/O/.dotfiles/actions/runs/12"),
            Some(("O/.dotfiles".into(), 12, None))
        );
        assert_eq!(parse_gh("https://github.com/O/../actions/runs/12"), None);
        assert_eq!(parse_gh("https://github.com/O/./actions/runs/12"), None);
        assert_eq!(
            parse_gh("https://github.com/O/.../actions/runs/12"),
            Some(("O/...".into(), 12, None))
        );
        assert_eq!(parse_gh("https://github.com/-x/r/actions/runs/12"), None);
        assert_eq!(parse_gh("https://github.com/O/-r/actions/runs/12"), None);
    }
}
