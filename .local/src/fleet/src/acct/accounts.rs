//! The accounts file as `.local/lib/accounts.sh` reads it, and the paths a launch verb works from:
//! the environment the bash entry read, resolved once.

use agent_core::account::norm_dir;
use std::path::{Path, PathBuf};

/// A variable as bash's `${NAME:-}` reads it: empty is unset.
pub fn env_set(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Where a launch verb reads and writes, from the environment and the checkout this binary is in.
pub struct Ctx {
    pub home: PathBuf,
    /// `~/.claude`, the main account's dir.
    pub main_dir: PathBuf,
    pub accounts_file: PathBuf,
    /// The 0600 copies `token push` writes for a machine with no unlocked rbw.
    pub token_dir: PathBuf,
    /// `<checkout>/.local`: its `bin/` (token-expiry, the bash entry's links) and `lib/`.
    pub local: PathBuf,
    /// The bash entry, `<checkout>/.local/src/claude-acct/claude-acct`.
    pub entry: PathBuf,
}

impl Ctx {
    /// `bash_dir` is the bash tool's folder, `<checkout>/.local/src/claude-acct`.
    pub fn new(bash_dir: &Path) -> Ctx {
        let home = PathBuf::from(env_set("HOME").unwrap_or_default());
        let config = env_set("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        Ctx {
            main_dir: home.join(".claude"),
            accounts_file: env_set("CLAUDE_ACCT_CONFIG")
                .map(PathBuf::from)
                .unwrap_or_else(|| config.join("claude-acct/accounts")),
            token_dir: env_set("CLAUDE_ACCT_TOKEN_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| config.join("claude-acct/tokens")),
            local: bash_dir.join("../.."),
            entry: bash_dir.join("claude-acct"),
            home,
        }
    }

    /// `(name, dir)` per account line: dir empty for the main one, a leading `~` made `$HOME`.
    pub fn accounts(&self) -> Vec<(String, String)> {
        let text = std::fs::read(&self.accounts_file).unwrap_or_default();
        let home = self.home.to_string_lossy();
        parse_accounts(&String::from_utf8_lossy(&text), &home)
    }

    /// That account's dir (empty for main), or the line `dir_of` prints for a name the file lacks.
    pub fn dir_of(&self, name: &str) -> Result<String, String> {
        let all = self.accounts();
        if let Some((_, d)) = all.iter().find(|(n, _)| n == name) {
            return Ok(d.clone());
        }
        let have: Vec<_> = all.into_iter().map(|(n, _)| n).collect();
        Err(format!(
            "no account '{name}' in {} (have: {})",
            self.accounts_file.display(),
            have.join(" ")
        ))
    }

    /// The account a name or a dir names: `-` and empty are main, a dir is compared as `accounts`
    /// spells it. `None` when the file has no such account.
    pub fn acct_name(&self, arg: &str) -> Option<String> {
        let want = if arg == "-" { "" } else { arg };
        let want = match want.strip_prefix('~') {
            Some(rest) => format!("{}{rest}", self.home.display()),
            None => want.to_string(),
        };
        let want = norm_dir(&want, &self.home);
        self.accounts()
            .into_iter()
            .find(|(n, d)| n == arg || norm_dir(d, &self.home) == want)
            .map(|(n, _)| n)
    }

    /// The account named for a dir as `accounts` spells it: the file's own name for that dir, else
    /// the dir itself, else `default`.
    pub fn name_of(&self, dir: &str) -> String {
        match self.accounts().into_iter().find(|(_, d)| d == dir) {
            Some((n, _)) => n,
            None if dir.is_empty() => "default".into(),
            None => dir.into(),
        }
    }
}

/// `accounts`: `read -r name dir` per line (the dir is the rest of the line, trimmed), a blank or
/// `#` name skipped, `-` the main account. A last line with no newline is not read, as `read`
/// does not read it, so the bash readers and this one list the same accounts.
pub fn parse_accounts(text: &str, home: &str) -> Vec<(String, String)> {
    let whole = text.rfind('\n').map_or("", |i| &text[..i]);
    whole
        .split('\n')
        .filter_map(|line| {
            let line = line.trim_matches(|c| c == ' ' || c == '\t');
            let (name, dir) = match line.find([' ', '\t']) {
                Some(i) => (
                    &line[..i],
                    line[i..].trim_matches(|c| c == ' ' || c == '\t'),
                ),
                None => (line, ""),
            };
            if name.is_empty() || name.starts_with('#') {
                return None;
            }
            let dir = match dir {
                "-" => String::new(),
                d => match d.strip_prefix('~') {
                    Some(rest) => format!("{home}{rest}"),
                    None => d.to_string(),
                },
            };
            Some((name.to_string(), dir))
        })
        .collect()
}

/// The command's stdout less its trailing newlines, when it ran and exited 0. Its stdin is null;
/// its stderr is the caller's to set.
pub fn stdout_of(cmd: &mut std::process::Command) -> Option<String> {
    let out = cmd.stdin(std::process::Stdio::null()).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    out.status
        .success()
        .then(|| text.trim_end_matches('\n').to_string())
}

/// A new file at `path` with `mode`, holding `body`; fails when one is there already.
pub fn write_new(path: &Path, body: &[u8], mode: u32) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::File::options()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .and_then(|mut f| f.write_all(body))
}

/// The first executable `name` on PATH, as `command -v` finds it.
pub fn which(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| {
            std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// `s` as one shell word, `printf %q` style: bare when every byte is safe, else backslashed, or
/// `$'...'` when it holds a control character.
pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    // `#` and `~` are special only as a word's first byte, as bash's %q has them.
    let safe = |i: usize, c: char| {
        c.is_ascii_alphanumeric()
            || "_./-,:=+@%".contains(c)
            || !c.is_ascii()
            || (i > 0 && (c == '#' || c == '~'))
    };
    if s.chars().any(|c| c.is_control()) {
        let mut out = String::from("$'");
        for c in s.chars() {
            match c {
                '\'' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                c if c.is_control() => out.push_str(&format!("\\{:03o}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('\'');
        return out;
    }
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        if !safe(i, c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn ctx(root: &Path) -> Ctx {
        Ctx {
            home: root.join("h"),
            main_dir: root.join("h/.claude"),
            accounts_file: root.join("accounts"),
            token_dir: root.join("tokens"),
            local: root.join(".local"),
            entry: root.join(".local/src/claude-acct/claude-acct"),
        }
    }

    #[test]
    fn accounts_reads_the_file_as_the_bash_reader_did() {
        let got = parse_accounts(
            "# name dir\nmain -\n\n  alt   ~/.claude-alt  \nbare\n#x /y\nb /d/b/\nunended /u",
            "/h",
        );
        assert_eq!(
            got,
            [
                ("main".into(), "".into()),
                ("alt".into(), "/h/.claude-alt".into()),
                ("bare".into(), "".into()),
                ("b".into(), "/d/b/".into()),
            ]
        );
    }

    #[test]
    fn acct_name_takes_a_name_or_a_dir_and_main_for_empty_and_dash() {
        let s = Scratch::new("acct-name");
        let c = ctx(&s.0);
        let alt = s.0.join("h/.claude-alt");
        write(
            &c.accounts_file,
            &format!("main -\nalt {}/\n", alt.display()),
        );
        assert_eq!(c.acct_name("alt").as_deref(), Some("alt"));
        assert_eq!(c.acct_name(&alt.to_string_lossy()).as_deref(), Some("alt"));
        assert_eq!(c.acct_name("~/.claude-alt").as_deref(), Some("alt"));
        assert_eq!(c.acct_name("").as_deref(), Some("main"));
        assert_eq!(c.acct_name("-").as_deref(), Some("main"));
        let main = format!("{}/", c.main_dir.display());
        assert_eq!(c.acct_name(&main).as_deref(), Some("main"));
        assert_eq!(c.acct_name("nope"), None);
        assert_eq!(
            c.dir_of("nope").unwrap_err(),
            format!(
                "no account 'nope' in {} (have: main alt)",
                c.accounts_file.display()
            )
        );
        assert_eq!(c.dir_of("main").unwrap(), "");
    }

    #[test]
    fn shell_quote_is_one_word() {
        assert_eq!(shell_quote("/h/.claude-b"), "/h/.claude-b");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("a b'c"), "a\\ b\\'c");
        assert_eq!(shell_quote("~x"), "\\~x");
        assert_eq!(shell_quote("o/r#1"), "o/r#1");
        assert_eq!(shell_quote("#x"), "\\#x");
        assert_eq!(shell_quote("a~b"), "a~b");
        assert_eq!(shell_quote("a\nb"), "$'a\\012b'");
    }
}
