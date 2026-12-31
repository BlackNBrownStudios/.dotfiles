//! What a command counts as by `time-use.conf`: a merge gate, a test run, a build or a plain job,
//! read from the command line or from the session-written script it runs.

use std::fs;
use std::path::Path;

use super::shell::{heredocs_dropped, next_word, past_wrapper, runs, unquoted, COMMAND_STARTS};
use super::Wait;

/// A session-written script bigger than this is not read for what it runs.
const WRAPPER_MAX_BYTES: u64 = 64 * 1024;

/// Which commands are a merge gate or a test run. Content, so it lives in dotfiles config.
const TIME_USE_CONF: &str = ".config/agent-panel/time-use.conf";

/// `<gate|test|build|poll> <text>` lines. The first line whose text `runs` in a command wins.
pub(super) fn job_patterns(conf: &str) -> Vec<(Wait, &str)> {
    conf.lines()
        .filter_map(|l| {
            let (kind, text) = l.trim().split_once(char::is_whitespace)?;
            match kind {
                "gate" => Some((Wait::Gate, text.trim())),
                "test" => Some((Wait::Test, text.trim())),
                "build" => Some((Wait::Build, text.trim())),
                "poll" => Some((Wait::Poll, text.trim())),
                _ => None,
            }
        })
        .collect()
}

/// Every word of `text` is in `command`, in any order.
fn has_words(command: &str, text: &str) -> bool {
    text.split_whitespace().all(|word| command.contains(word))
}

/// What `command` counts as: the first line of `patterns` whose text `runs` in it, else `gate`
/// for a loop that sleeps and holds a `poll` line's words (a `curl` of a commit's CI status,
/// whose URL is no command word), else `jobs`.
pub(super) fn job_wait(command: &str, patterns: &[(Wait, &str)]) -> Wait {
    if !patterns.iter().any(|(_, text)| has_words(command, text)) {
        return Wait::Jobs;
    }
    let shell = unquoted(command);
    if let Some((wait, _)) = patterns
        .iter()
        .find(|(wait, text)| *wait != Wait::Poll && runs(&shell, text))
    {
        return *wait;
    }
    // The URL may be quoted, so it is read with the quotes still in.
    let body = heredocs_dropped(command);
    let polls = patterns
        .iter()
        .any(|(wait, text)| *wait == Wait::Poll && has_words(&body, text));
    if polls && ["for", "while", "until"].iter().any(|k| runs(&shell, k)) && runs(&shell, "sleep") {
        Wait::Gate
    } else {
        Wait::Jobs
    }
}

/// What a session-written script counts as, read by what it runs: for each command word of `command`
/// that names a file (a path or `*.sh`, joined to `cwd` as the shell would), the strongest
/// `job_wait` of those files' text. So `bash Logs/gate-land.sh`, which calls `scripts/test/suite.sh`,
/// is a gate, where its command line names none. One level: a script that runs another script of
/// the session's own stays a job. A script gone from disk, over WRAPPER_MAX_BYTES, or named after
/// a `cd` is a plain job, and the class is the file's text now, not when the command ran.
pub(super) fn wrapper_wait(command: &str, cwd: &str, patterns: &[(Wait, &str)]) -> Wait {
    if cwd.is_empty() {
        return Wait::Jobs;
    }
    let strength = |w: Wait| match w {
        Wait::Gate => 3,
        Wait::Test => 2,
        Wait::Build => 1,
        _ => 0,
    };
    let command = unquoted(command);
    let mut best = Wait::Jobs;
    for segment in command.split(COMMAND_STARTS) {
        let mut rest = segment.trim_start();
        while let Some(next) = past_wrapper(rest) {
            rest = next;
        }
        let word = next_word(rest).0;
        if word.starts_with('-') || !(word.contains('/') || word.ends_with(".sh")) {
            continue;
        }
        let path = Path::new(cwd).join(word);
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > WRAPPER_MAX_BYTES {
            continue;
        }
        if let Ok(text) = fs::read_to_string(&path) {
            let wait = job_wait(&text, patterns);
            if strength(wait) > strength(best) {
                best = wait;
            }
        }
    }
    best
}

/// With no config every job counts as `jobs`, which is still true.
pub(super) fn time_use_conf() -> String {
    fs::read_to_string(time_use_conf_path()).unwrap_or_default()
}

/// The conf the classes are read from: `TIME_USE_CONF`, else the deployed one.
fn time_use_conf_path() -> std::path::PathBuf {
    match std::env::var_os("TIME_USE_CONF").filter(|p| !p.is_empty()) {
        Some(p) => p.into(),
        None => crate::session::home().join(TIME_USE_CONF),
    }
}

/// What a shell command counts as by `time-use.conf`, for a reader that counts a session's test
/// runs and CI polls (fleet's session outcomes).
pub struct Commands {
    conf: String,
    from: String,
}

impl Commands {
    /// The classes of `TIME_USE_CONF`, else the deployed conf; one that cannot be read has none.
    pub fn load() -> Commands {
        Commands {
            conf: time_use_conf(),
            from: time_use_conf_path().display().to_string(),
        }
    }

    pub fn of(conf: &str) -> Commands {
        Commands {
            conf: conf.to_string(),
            from: String::new(),
        }
    }

    /// Why nothing can be classed: the conf has no gate, test or build line. None when it has one.
    pub fn missing(&self) -> Option<String> {
        job_patterns(&self.conf).is_empty().then(|| {
            format!(
                "no gate or test line in {}; every command counts as jobs",
                self.from
            )
        })
    }

    /// `gate`, `test`, `build` or `jobs`: the command's own class, or with a `cwd` the strongest
    /// class of the scripts it runs when it names no line itself (`wrapper_wait`).
    pub fn class(&self, command: &str, cwd: Option<&str>) -> &'static str {
        let patterns = job_patterns(&self.conf);
        let wait = match (job_wait(command, &patterns), cwd) {
            (Wait::Jobs, Some(cwd)) => wrapper_wait(command, cwd, &patterns),
            (wait, _) => wait,
        };
        match wait {
            Wait::Gate => "gate",
            Wait::Test => "test",
            Wait::Build => "build",
            _ => "jobs",
        }
    }
}
