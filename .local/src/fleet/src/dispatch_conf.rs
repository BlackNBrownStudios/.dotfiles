//! The dispatch tuning a native verb reads, as the bash entry's `dispatch_conf_load` sets it: a
//! `DISPATCH_*` value from the environment, else its live `dispatch.*` setting, else the first bare
//! `KEY=value` line of fleet-dispatch.conf. A key
//! the code needs and none of them sets is a refusal that names the conf, exit 78, never a default:
//! the conf is the one home of the tuning. A top module, with [`dir`], because fleet-bench and
//! agent-queue's settle-after read both too.

use agent_core::conf::shell_quote;
use agent_core::settings::{model_ok, MODEL_WORDS};
use fleet_base::clock;
use std::path::{Path, PathBuf};

/// The bash entry's `EX_CONFIG`. // mechanism: sysexits.h's code for a conf fault, no operator choice
pub const EX_CONFIG: i32 = 78;

pub struct Conf {
    file: PathBuf,
    /// The live overrides first, then the conf's lines, each in order: the first of a key wins.
    pairs: Vec<(String, String)>,
}

/// `dispatch_conf_pairs`' sed: each line that is a bare `DISPATCH_X=value`, the value with at most one
/// quote at each end taken off and none inside; anything else sets nothing.
pub fn conf_lines(text: &str) -> Vec<(String, String)> {
    let quote = |c: char| c == '"' || c == '\'';
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            let name = k.strip_prefix("DISPATCH_")?;
            if !name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            {
                return None;
            }
            let v = v.strip_prefix(quote).unwrap_or(v);
            let end = v.find(quote).unwrap_or(v.len());
            let rest = v[end..].strip_prefix(quote).unwrap_or(&v[end..]);
            rest.trim()
                .is_empty()
                .then(|| (k.to_string(), v[..end].to_string()))
        })
        .collect()
}

impl Conf {
    /// The conf of this checkout: `$DISPATCH_CONF`, else `~/.config/agentctl/agents/fleet-dispatch.conf`,
    /// under the live `dispatch.*` overrides; Err names a malformed override or an unreadable setting layer.
    pub fn load() -> Result<Conf, String> {
        Conf::load_at(&Conf::path())
    }

    /// `$DISPATCH_CONF`, else `~/.config/agentctl/agents/fleet-dispatch.conf`.
    pub fn path() -> PathBuf {
        fleet_base::exported::var_os("DISPATCH_CONF")
            .filter(|v| !v.is_empty())
            .map_or_else(
                || agent_core::session::home().join(".config/agentctl/agents/fleet-dispatch.conf"),
                PathBuf::from,
            )
    }

    /// [`Conf::load`] over the conf at `file`.
    pub fn load_at(file: &Path) -> Result<Conf, String> {
        let settings = fleet_base::checkout::settings()?;
        let live = settings
            .overrides("dispatch")?
            .into_iter()
            .map(|(k, v)| (settings.conf_name(&k), v))
            .filter(|(k, _)| !k.is_empty())
            .collect();
        Ok(Conf::from(file, live))
    }

    pub fn from(file: &Path, live: Vec<(String, String)>) -> Conf {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let mut pairs = live;
        pairs.extend(conf_lines(&text));
        Conf {
            file: file.to_path_buf(),
            pairs,
        }
    }

    /// The key's value as written: the first pair, the environment not read.
    pub fn written(&self, key: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// The key's value: the environment's when it is set (even empty), else [`Conf::written`].
    pub fn get(&self, key: &str) -> Option<String> {
        std::env::var(key)
            .ok()
            .or_else(|| self.written(key).map(String::from))
    }

    /// `get`, or the refusal the entry gives for a key no home sets.
    pub fn need(&self, key: &str) -> Result<String, String> {
        self.get(key).ok_or_else(|| {
            format!(
                "{} does not set {key} (each a bare KEY=VALUE line, no trailing comment); that conf is the one home of the dispatch tuning and the code holds no default",
                self.file.display()
            )
        })
    }

    pub fn whole(&self, key: &str) -> Result<i64, String> {
        let v = self.need(key)?;
        v.trim()
            .parse()
            .map_err(|_| format!("{key} is {v:?}, not a whole number"))
    }

    /// MAX_LOAD, the load per core a pace holds: DISPATCH_MAX_LOAD scaled by the machine level, as the
    /// bash entry scales it (`level_scale`). No `MAX_LOAD` in the environment overrides it, as none does
    /// the entry's, so the pace gate and the room read one figure.
    pub fn max_load(&self) -> Result<String, String> {
        let v = self.need("DISPATCH_MAX_LOAD")?;
        let scaled = agent_core::machine_mode::level_scale(&[("DISPATCH_MAX_LOAD", &v)]);
        Ok(scaled.into_iter().next().unwrap_or(v))
    }

    /// WAKE_SETTLE_MIN, the minutes a start takes to settle: the setting `pace.WAKE_SETTLE_MIN`, as the
    /// bash entry reads it.
    pub fn wake_settle_min(&self) -> Result<String, String> {
        fleet_base::checkout::settings()?.get("pace.WAKE_SETTLE_MIN")
    }

    /// The launch-line prefix that says which model the names `opus` and `sonnet` mean in a session
    /// the fleet starts or resumes, its subagents included: the conf's `DISPATCH_OPUS_MODEL` and
    /// `DISPATCH_SONNET_MODEL` lines. A name with no conf line keeps Claude Code's own meaning, the newest.
    /// Never in .claude/settings.json: the human's own sessions keep the model they pick (ar-11600).
    pub fn model_env(&self) -> Result<String, String> {
        let mut out = String::new();
        for (key, name) in [
            ("DISPATCH_OPUS_MODEL", "ANTHROPIC_DEFAULT_OPUS_MODEL"),
            ("DISPATCH_SONNET_MODEL", "ANTHROPIC_DEFAULT_SONNET_MODEL"),
        ] {
            let Some(id) = self.get(key).filter(|v| !v.is_empty()) else {
                continue;
            };
            if !model_ok(&id) {
                return Err(format!("{key} is '{id}', not {MODEL_WORDS}"));
            }
            out += &format!("{name}={} ", shell_quote(&id));
        }
        Ok(out)
    }
}

/// Whether an item's `origin` says a start of the fleet opened its session, so a resume of it takes
/// [`Conf::model_env`]. None is the human's own session, which filed the item itself, and a resume of
/// one keeps none; `resume` is a fleet item resumed (startfresh.rs records it only on an item with an
/// origin), so a second resume keeps the pin too (ar-11643). `scratch` is the human's own send.
pub fn fleet_started(origin: &str) -> bool {
    matches!(origin, "run" | "hand" | "ask" | "resume")
}

/// The dispatch store's verdicts log, by its one-file path. It is kept as per-host segments in
/// `verdicts.d/` ([`agent_core::seglog`]); read and write it only through [`verdicts_read`],
/// [`verdicts_append`] and [`verdicts_touch`], never as a file (ar-13271).
pub fn verdicts_file() -> PathBuf {
    agent_core::store::dispatch_dir().join("verdicts.jsonl")
}

/// `text` (whole lines) added to this machine's live segment of the verdicts log at `file`.
pub fn verdicts_append(file: &Path, text: &str) -> std::io::Result<()> {
    let log = agent_core::seglog::Log::at(file)?;
    log.append(
        &crate::hosts::this_host(),
        text,
        agent_core::seglog::cap_bytes(),
    )
}

/// The verdicts log at `file` as it is stored, every machine's lines in [`agent_core::seglog`] order,
/// for a reader that only searches it. Empty when there is no such log; any other fault is an Err that
/// names the log, so no reader takes one for a row with no failures (ar-13447).
pub fn verdicts_read_raw(file: &Path) -> Result<String, String> {
    match agent_core::seglog::Log::at(file).and_then(|log| log.read()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        read => read.map_err(|e| format!("the verdicts {} could not be read: {e}", file.display())),
    }
}

/// The verdicts log at `file`, every machine's lines, oldest first by each line's own `at` (every
/// writer stamps one; a line with none, a fixture's, takes the stamp of the line before it), for a
/// reader that takes the last line of a row. Empty and Err as [`verdicts_read_raw`] has them.
pub fn verdicts_read(file: &Path) -> Result<String, String> {
    let text = verdicts_read_raw(file)?;
    let stamp = |l: &str| fleet_base::json::parse(l).and_then(|v| clock::epoch_of(v.str_at("at")));
    let mut last = i64::MIN;
    let mut rows: Vec<(i64, &str)> = text
        .lines()
        .map(|l| {
            last = stamp(l).unwrap_or(last);
            (last, l)
        })
        .collect();
    rows.sort_by_key(|r| r.0);
    Ok(rows.iter().map(|r| format!("{}\n", r.1)).collect())
}

/// When a verdict was last written to the log at `file`; none for a log not there.
pub fn verdicts_modified(file: &Path) -> Option<std::time::SystemTime> {
    agent_core::seglog::Log::at(file).ok()?.modified()
}

/// [`verdicts_modified`] in epoch seconds; 0 for a log not there.
pub fn verdicts_mtime(file: &Path) -> i64 {
    verdicts_modified(file)
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

/// The verdicts log at `file` marked as written now, with no line added (a budget stop leaves no
/// verdict, yet the pass tail must read the log as newer than its candidates snapshot).
pub fn verdicts_touch(file: &Path) -> std::io::Result<()> {
    agent_core::seglog::Log::at(file)?.touch(&crate::hosts::this_host())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn the_verdicts_log_reads_every_machines_lines_oldest_first_and_a_touch_adds_none() {
        let d = Scratch::new("verdicts-log");
        let file = d.join("verdicts.jsonl");
        std::fs::write(
            &file,
            "{\"k\":\"old\",\"at\":\"2026-12-01T10:00:00-08:00\"}\n",
        )
        .unwrap();
        verdicts_append(
            &file,
            "{\"k\":\"new\",\"at\":\"2026-12-03T10:00:00-08:00\"}\n",
        )
        .unwrap();
        let peer = agent_core::seglog::Log::at(&file).unwrap();
        peer.append(
            "a-peer",
            "{\"k\":\"mid\",\"at\":\"2026-12-02T10:00:00-08:00\"}\n{\"k\":\"bare\"}",
            1 << 20,
        )
        .unwrap();
        let keys: Vec<String> = verdicts_read(&file)
            .unwrap()
            .lines()
            .map(|l| fleet_base::json::parse(l).unwrap().str_at("k").to_string())
            .collect();
        assert_eq!(keys, ["old", "mid", "bare", "new"]);
        let at = verdicts_mtime(&file);
        assert!(at > 0);
        verdicts_touch(&file).unwrap();
        assert_eq!(verdicts_read(&file).unwrap().lines().count(), 4);
        // NEGATIVE CONTROL: a log nobody wrote reads empty, and as never written
        let none = d.join("none.jsonl");
        assert_eq!(verdicts_read(&none).as_deref(), Ok(""));
        assert_eq!(verdicts_mtime(&none), 0);
    }

    #[test]
    fn a_verdicts_log_that_does_not_read_is_an_err_that_names_it() {
        let d = Scratch::new("verdicts-fault");
        let file = d.join("verdicts.jsonl");
        std::fs::create_dir(&file).unwrap();
        for read in [verdicts_read(&file), verdicts_read_raw(&file)] {
            let e = read.unwrap_err();
            assert!(e.contains(&file.display().to_string()), "{e}");
        }
    }

    #[test]
    fn a_pinned_name_is_on_the_launch_line_and_an_unset_one_is_not() {
        let env = |live: &[(&str, &str)]| {
            let live = live.iter().map(|(k, v)| (k.to_string(), v.to_string()));
            Conf::from(Path::new("/nonexistent"), live.collect()).model_env()
        };
        assert_eq!(
            env(&[("DISPATCH_OPUS_MODEL", "claude-opus-5-5"), ("DISPATCH_SONNET_MODEL", "claude-sonnet-5-5")]).unwrap(),
            "ANTHROPIC_DEFAULT_OPUS_MODEL=claude-opus-5-5 ANTHROPIC_DEFAULT_SONNET_MODEL=claude-sonnet-5-5 "
        );
        assert_eq!(
            env(&[
                ("DISPATCH_OPUS_MODEL", ""),
                ("DISPATCH_SONNET_MODEL", "claude-opus-9[1m]")
            ])
            .unwrap(),
            "ANTHROPIC_DEFAULT_SONNET_MODEL=claude-opus-9\\[1m\\] "
        );
        assert_eq!(env(&[]).unwrap(), "");
        assert!(env(&[("DISPATCH_OPUS_MODEL", "opus")])
            .unwrap_err()
            .contains("DISPATCH_OPUS_MODEL is 'opus'"));
    }

    #[test]
    fn a_bare_line_sets_its_key_and_a_quote_is_taken_off() {
        let t = "# c\nDISPATCH_A=3\nDISPATCH_B=\"x y\"\nDISPATCH_C='z'  \nDISPATCH_D=\nOTHER=1\ndispatch_e=2\nDISPATCH_F=a\"b\"\n";
        let p = conf_lines(t);
        let get = |k: &str| p.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("DISPATCH_A"), Some("3"));
        assert_eq!(get("DISPATCH_B"), Some("x y"));
        assert_eq!(get("DISPATCH_C"), Some("z"));
        assert_eq!(get("DISPATCH_D"), Some(""));
        // NEGATIVE CONTROLS: another prefix, a lower-case name, a quote inside the value set nothing
        assert_eq!(get("OTHER"), None);
        assert_eq!(get("dispatch_e"), None);
        assert_eq!(get("DISPATCH_F"), None);
    }

    #[test]
    fn a_live_override_beats_the_conf_line_and_a_missing_key_names_the_conf() {
        let dir = std::env::temp_dir().join(format!("dconf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("c.conf");
        std::fs::write(
            &f,
            "DISPATCH_UNIT_TEST_A=1\nDISPATCH_UNIT_TEST_A=2\nDISPATCH_UNIT_TEST_B=7\n",
        )
        .unwrap();
        let c = Conf::from(&f, vec![("DISPATCH_UNIT_TEST_B".into(), "9".into())]);
        assert_eq!(c.get("DISPATCH_UNIT_TEST_A").as_deref(), Some("1"));
        assert_eq!(c.whole("DISPATCH_UNIT_TEST_B"), Ok(9));
        let e = c.need("DISPATCH_UNIT_TEST_NOPE").unwrap_err();
        assert!(
            e.contains("c.conf does not set DISPATCH_UNIT_TEST_NOPE"),
            "{e}"
        );
        assert!(Conf::from(&dir.join("none"), vec![])
            .get("DISPATCH_UNIT_TEST_A")
            .is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
