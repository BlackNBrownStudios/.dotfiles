//! The dispatch tuning a native verb reads, as the bash entry's `dispatch_conf_load` sets it: a
//! `DISPATCH_*` value from the environment, else its live `dispatch.*` setting, else the first bare
//! `KEY=value` line of fleet-dispatch.conf (.local/lib/dispatch-conf.sh holds the bash side). A key
//! the code needs and none of them sets is a refusal that names the conf, exit 78, never a default:
//! the conf is the one home of the tuning. A top module, with [`dir`], because fleet-bench and
//! agent-queue's settle-after read both too and tests/pick.sh reaches by top module: under `dispatch` every dispatch change picked bench's tests.

use agent_core::settings::Settings;
use std::path::{Path, PathBuf};

/// The bash entry's `EX_CONFIG`. // mechanism: sysexits.h's code for a conf fault, no operator choice
pub const EX_CONFIG: i32 = 78;

/// DIR: dispatch's synced store, `$FLEET_DISPATCH_DIR` else the agent store's `dispatch` dir.
pub fn dir() -> PathBuf {
    agent_core::store::env_dir("FLEET_DISPATCH_DIR", "dispatch")
}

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
        std::env::var_os("DISPATCH_CONF")
            .filter(|v| !v.is_empty())
            .map_or_else(
                || agent_core::session::home().join(".config/agentctl/agents/fleet-dispatch.conf"),
                PathBuf::from,
            )
    }

    /// [`Conf::load`] over the conf at `file`.
    pub fn load_at(file: &Path) -> Result<Conf, String> {
        Conf::under(file, &crate::front::settings()?)
    }

    /// [`Conf::load`] for a binary installed outside a checkout (`notes`), whose own path names no
    /// settings layer: `repo` stands for the checkout, which only a conf at a relative path is read
    /// from, and dispatch's is not one.
    pub fn load_in(repo: &Path) -> Result<Conf, String> {
        Conf::under(&Conf::path(), &Settings::from_env(repo)?)
    }

    /// The conf at `file` under the live `dispatch.*` overrides of `settings`.
    fn under(file: &Path, settings: &Settings) -> Result<Conf, String> {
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

    pub fn file(&self) -> &Path {
        &self.file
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
}

/// The dispatch store's verdicts file.
pub fn verdicts_file() -> PathBuf {
    dir().join("verdicts.jsonl")
}

#[cfg(test)]
mod tests {
    use super::*;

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
