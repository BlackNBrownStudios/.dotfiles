//! The Forgejo API token this machine uses, read in the one order every caller shares: FORGEJO_TOKEN
//! when set (a caller or a unit passes it in), else the first line of the bot token file, written on
//! every fleet machine by home-config role fleet-worker from SOPS. rbw is no source: its Forgejo
//! entry is the human's site admin, which no agent acts as (hc-2681). The `forgejo-token` bin prints
//! it; fleet-forge's API verbs and its `credential` verb read it in process.

use std::path::PathBuf;

/// Where the token may come from, first to last. Each field is its env seam's value.
#[derive(Debug, Clone, PartialEq)]
pub struct Sources {
    /// FORGEJO_TOKEN, empty when unset.
    pub env: String,
    /// FORGEJO_TOKEN_FILE, default `~/.config/forgejo/token`.
    pub file: PathBuf,
}

impl Sources {
    /// The sources the environment names.
    pub fn from_env() -> Sources {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Sources {
            env: var("FORGEJO_TOKEN").unwrap_or_default(),
            file: var("FORGEJO_TOKEN_FILE").map_or_else(
                || crate::paths::home_or_empty().join(".config/forgejo/token"),
                PathBuf::from,
            ),
        }
    }

    /// The token, or why none: one line naming every source tried.
    pub fn read(&self) -> Result<String, String> {
        if !self.env.is_empty() {
            return Ok(self.env.clone());
        }
        // Whitespace goes: a CRLF or trailing space would ride into the header and 401.
        let from_file = std::fs::read_to_string(&self.file)
            .ok()
            .and_then(|t| {
                t.lines()
                    .next()
                    .map(|l| l.split_whitespace().collect::<String>())
            })
            .unwrap_or_default();
        if !from_file.is_empty() {
            return Ok(from_file);
        }
        Err(format!(
            "no token: FORGEJO_TOKEN unset, {} missing or empty",
            self.file.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources(dir: &std::path::Path) -> Sources {
        Sources {
            env: String::new(),
            file: dir.join("token"),
        }
    }

    #[test]
    fn the_env_wins_then_the_file_line_then_a_reason_naming_each_source() {
        let dir = std::env::temp_dir().join(format!("forge-token-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = sources(&dir);
        let why = s.read().unwrap_err();
        assert!(
            why.contains("FORGEJO_TOKEN unset") && why.contains("token missing or empty"),
            "{why}"
        );
        std::fs::write(dir.join("token"), " t0k \r\nsecond\n").unwrap();
        assert_eq!(s.read().unwrap(), "t0k");
        s.env = "from-env".into();
        assert_eq!(s.read().unwrap(), "from-env");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
