//! agentctl, the runners' tool: `.local/bin/agentctl` links to its front (`src/bin/agentctl.rs`), whose
//! verbs are [`cli::main`]. The conf loader is `conf`; the read verbs `list` and `liveness`; the unit
//! verbs (`start`, `stop`, `enable`, `logs`, `budget`, ...) `control`, the timers `reload`, and the status
//! contract (`report`, the units' start and stop hooks) `report`.
//!
//! [`Env`] is what every verb reads: the conf and state dirs, the lanes and the settings, each from the
//! variable the bash read (`AGENTCTL_CONF_DIR`, `AGENTCTL_STATE_DIR`, `AGENTCTL_LANES_FILE`, ...).

pub mod cli;
pub(crate) mod conf;
pub(crate) mod control;
pub(crate) mod list;
pub(crate) mod liveness;
pub(crate) mod reload;
pub(crate) mod report;
pub(crate) mod unit;

pub(crate) use crate::acct::route::digits as count;
use crate::dispatch::ledgers::ledger_value;
pub(crate) use crate::sessions::browsers::mtime;
use agent_core::settings::{self, Paths, Settings};
use std::path::{Path, PathBuf};

/// What the verbs read, resolved once per call.
pub(crate) struct Env {
    pub conf_dir: PathBuf,
    pub state_dir: PathBuf,
    /// The lanes a conf's LANE= may name, in the order `list` shows them: the lanes.tsv rows whose
    /// `lane` column (the fourth) is yes. A missing file leaves none, so every conf reads invalid and
    /// names the file, rather than running on a second list here.
    pub lanes: Vec<String>,
    pub lanes_file: PathBuf,
    /// Where a runner's SKILL can live: a skill directory (`<name>/SKILL.md`) or a slash command
    /// (`<name>.md`, `ns:name` at `<ns>/<name>.md`).
    pub skills_dir: PathBuf,
    pub commands_dir: PathBuf,
    pub settings: Settings,
}

/// `$K` as a path when set and not empty, else `dflt`.
fn path_or(k: &str, dflt: PathBuf) -> PathBuf {
    fleet_base::env_set(k).map_or(dflt, PathBuf::from)
}

impl Env {
    pub(crate) fn from_env() -> Env {
        let home = agent_core::session::home();
        let config = path_or("XDG_CONFIG_HOME", home.join(".config"));
        let lanes_file = path_or("AGENTCTL_LANES_FILE", config.join("agentctl/lanes.tsv"));
        let repo = fleet_base::checkout::local()
            .map(|l| settings::checkout(&l))
            .unwrap_or_default();
        let paths = Paths::from_env(&repo);
        Env {
            conf_dir: agent_core::conf::runner_dir(),
            state_dir: path_or("AGENTCTL_STATE_DIR", home.join(".local/state/agentctl")),
            lanes: std::fs::read_to_string(&lanes_file)
                .map(|t| lanes_of(&t))
                .unwrap_or_default(),
            lanes_file,
            skills_dir: path_or("AGENTCTL_SKILLS_DIR", home.join(".claude/skills")),
            commands_dir: path_or("AGENTCTL_COMMANDS_DIR", home.join(".claude/commands")),
            settings: Settings::load_or_empty(paths),
        }
    }

    /// Every `<name>.conf` in the conf dir, by name.
    pub(crate) fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(&self.conf_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_file())
            .filter_map(|e| {
                e.file_name()
                    .to_str()?
                    .strip_suffix(".conf")
                    .map(str::to_string)
            })
            .collect();
        out.sort();
        out
    }

    pub(crate) fn conf_path(&self, name: &str) -> PathBuf {
        self.conf_dir.join(format!("{name}.conf"))
    }

    /// `<state>/<name>/<file>`.
    pub(crate) fn state(&self, name: &str, file: &str) -> PathBuf {
        self.state_dir.join(name).join(file)
    }

    /// The runner's verdict file, written by proof_report.
    pub(crate) fn outcome_file(&self, name: &str) -> PathBuf {
        self.state(name, "last-outcome")
    }

    /// `<state>/<name>.<stream>.log`, the unit's own output.
    pub(crate) fn log(&self, name: &str, stream: &str) -> PathBuf {
        self.state_dir.join(format!("{name}.{stream}.log"))
    }

    /// yes, no or invalid: the runner's switch, its conf under a live override (settings).
    pub(crate) fn enabled(&self, name: &str) -> String {
        self.settings.runner_enabled(name, &self.conf_path(name))
    }

    /// KEY's value in the runner's status file (the status contract in agentctl), empty when none.
    pub(crate) fn status_get(&self, name: &str, key: &str) -> String {
        let text = std::fs::read_to_string(self.state(name, "status")).unwrap_or_default();
        ledger_value(&text, key).unwrap_or_default().to_string()
    }
}

/// The lanes of a lanes.tsv: column 1 of each row not a comment whose column 4 is yes.
fn lanes_of(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| !l.starts_with('#') && fleet_base::field(l, 3) == "yes")
        .map(|l| fleet_base::field(l, 0).to_string())
        .collect()
}

/// A span as `agentctl` prints one: 42s, 3m5s, 2h10m, 1d4h.
pub(crate) fn fmt_dur(s: i64) -> String {
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m{}s", s / 60, s % 60)
    } else if s < 86400 {
        format!("{}h{}m", s / 3600, (s % 3600) / 60)
    } else {
        format!("{}d{}h", s / 86400, (s % 86400) / 3600)
    }
}

/// A file's text with its trailing newlines cut, as `$(cat f)` reads it; None when it cannot be read.
pub(crate) fn read_trim(p: &Path) -> Option<String> {
    std::fs::read_to_string(p)
        .ok()
        .map(|t| t.trim_end_matches('\n').to_string())
}

/// The bash `die`: the message behind `agentctl: ` on stderr, exit 1.
pub(crate) fn die(msg: &str) -> i32 {
    eprintln!("agentctl: {msg}");
    1
}

/// Each runner whose name starts with `prefix` and whether it is on, by name. One whose conf is invalid
/// is off, since no start of it loads; Err when the conf dir cannot be read.
pub fn switches(prefix: &str) -> Result<Vec<(String, bool)>, String> {
    switches_in(&Env::from_env(), prefix)
}

fn switches_in(env: &Env, prefix: &str) -> Result<Vec<(String, bool)>, String> {
    std::fs::read_dir(&env.conf_dir).map_err(|e| format!("{}: {e}", env.conf_dir.display()))?;
    let mut names = env.names();
    names.retain(|n| n.starts_with(prefix));
    let on = |n: &str| conf::load(env, n).is_ok_and(|a| a.get("ENABLED") == "yes");
    Ok(names
        .into_iter()
        .map(|n| {
            let on = on(&n);
            (n, on)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_is_the_override_over_a_conf_that_loads() {
        let dir = std::env::temp_dir().join(format!("agentctl-switches-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let put = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
        let conf = |n: &str, more: &str| {
            let text =
                format!("NAME={n}\nCOMMAND=true\nLANE=deliver\nDESCRIPTION=d\nEFFECT=none\n{more}");
            put(&format!("{n}.conf"), &text);
        };
        conf("inbox-plan", "ENABLED=yes\n"); // no KIND, so it never loads
        conf("inbox-size", "KIND=oneshot\nENABLED=no\n");
        conf("inbox-triage", "KIND=oneshot\nENABLED=yes\n");
        std::os::unix::fs::symlink(dir.join("gone"), dir.join("old-runner.conf")).unwrap();
        // a registry that cannot be read: the switch and its override need none
        let read = |prefix: &str| {
            let env = Env {
                conf_dir: dir.clone(),
                state_dir: dir.join("state"),
                lanes: vec!["deliver".into()],
                lanes_file: dir.join("lanes.tsv"),
                skills_dir: dir.join("skills"),
                commands_dir: dir.join("commands"),
                settings: Settings::load_or_empty(Paths {
                    registry: dir.join("none.json"),
                    overrides: dir.join("overrides"),
                    repo: dir.clone(),
                    now: 10,
                }),
            };
            switches_in(&env, prefix).unwrap()
        };
        let want = |triage: bool| {
            vec![
                ("inbox-plan".to_string(), false),
                ("inbox-size".to_string(), false),
                ("inbox-triage".to_string(), triage),
            ]
        };
        // NEGATIVE CONTROL: with no override the conf's own line decides.
        assert_eq!(read("inbox-"), want(true));
        put("overrides", "runner.inbox-triage.ENABLED|no|1||me\n");
        assert_eq!(read("inbox-"), want(false));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fmt_dur_names_the_two_largest_units() {
        assert_eq!(fmt_dur(42), "42s");
        assert_eq!(fmt_dur(185), "3m5s");
        assert_eq!(fmt_dur(7800), "2h10m");
        assert_eq!(fmt_dur(86400 + 4 * 3600 + 59), "1d4h");
    }

    #[test]
    fn a_lane_is_a_row_whose_fourth_column_is_yes() {
        let t =
            "# lane\twhat\twho\tlane\ncoordinate\tx\ty\tyes\nold\tx\ty\tno\ndeliver\ta\tb\tyes\n";
        assert_eq!(lanes_of(t), ["coordinate", "deliver"]);
    }
}
