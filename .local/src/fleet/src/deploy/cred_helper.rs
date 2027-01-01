//! The credential helpers a checkout's git config names that are not there. git runs a gone one, says
//! so on stderr and asks for a username, so each plain fetch or push of that clone fails while the
//! tools that carry their own credentials (`git_creds`) still work: dotfiles #8108 deleted
//! git-credential-forgejo while three machines' overlay clones named it, and no check read it (ar-13440).
use super::{git, home, nul_records};
use std::path::Path;

/// One config value that names a helper that is gone.
pub struct Gone {
    /// The config file that holds the value.
    pub file: String,
    pub key: String,
    /// The program it names. Never the whole value: an inline helper can hold a secret.
    pub program: String,
}

/// Every gone helper in the config git reads in `repo`, the files it includes and the user's own too.
pub fn gone(repo: &str) -> Vec<Gone> {
    let rows = nul_records(git(
        repo,
        &[
            "config",
            "-z",
            "--show-origin",
            "--get-regexp",
            r"^credential\.(.*\.)?helper$",
        ],
    ));
    // None when git cannot list its commands: a name is then unknown, not gone.
    let cmds = git(repo, &["--list-cmds=builtins,main,others"])
        .map(|o| String::from_utf8_lossy(&o).into_owned());
    rows.as_chunks::<2>()
        .0
        .iter()
        .filter_map(|[origin, entry]| {
            let (key, value) = entry.split_once('\n')?;
            let program = missing_program(value, cmds.as_deref())?;
            let file = origin.strip_prefix("file:").unwrap_or(origin);
            Some(Gone {
                file: if file.starts_with(".git/") {
                    format!("{repo}/{file}")
                } else {
                    file.to_string()
                },
                key: key.to_string(),
                program,
            })
        })
        .collect()
}

/// The program a helper value names, when it is not there. git runs `!cmd` and an absolute path under
/// sh, and any other value as `git credential-<value>`. A shell command is judged only when it starts
/// with a path: a bare word there (`!gh auth git-credential`) depends on the caller's PATH.
fn missing_program(value: &str, cmds: Option<&str>) -> Option<String> {
    let (shell, text) = match value.strip_prefix('!') {
        Some(cmd) => (true, cmd),
        None => (value.starts_with('/'), value),
    };
    let word = first_word(text);
    if !shell {
        let name = format!("credential-{word}");
        let gone = !word.is_empty() && !cmds?.lines().any(|c| c == name);
        let program = format!("git-{name}");
        return (gone && !installed(&program)).then_some(program);
    }
    let path = ["~/", "$HOME/", "${HOME}/"]
        .iter()
        .find_map(|p| word.strip_prefix(p))
        .map_or(word.clone(), |rest| format!("{}/{rest}", home()));
    (path.starts_with('/') && !agent_core::paths::executable(Path::new(&path))).then_some(path)
}

/// git lists the helpers on the caller's PATH, and over ssh that has no ~/.local/bin: look where
/// helpers are installed before calling one gone.
fn installed(program: &str) -> bool {
    let user = format!("{}/.local/bin", home());
    [user.as_str(), "/usr/local/bin", "/opt/homebrew/bin"]
        .iter()
        .any(|dir| agent_core::paths::executable(&Path::new(dir).join(program)))
}

/// The command word of a shell command: the first after any `NAME=value` settings, its quotes removed.
fn first_word(text: &str) -> String {
    let (mut word, mut quote) = (String::new(), None);
    let mut chars = text.trim_start().chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (None, '\'' | '"') => quote = Some(c),
            (None | Some('"'), '\\') => word.extend(chars.next()),
            (None, _) if c.is_whitespace() => {
                if !is_setting(&word) {
                    return word;
                }
                word.clear();
            }
            (None, ';' | '|' | '&' | '(' | ')') => return word,
            _ => word.push(c),
        }
    }
    word
}

/// An empty word counts: it is the run of blanks between two words.
fn is_setting(word: &str) -> bool {
    word.is_empty()
        || word.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CMDS: Option<&str> = Some("credential\ncredential-store\n");

    #[test]
    fn a_path_that_is_not_there_is_named() {
        for v in [
            "!/no/such/helper",
            "/no/such/helper --flag",
            "!HOSTS=git.example '/no/such/helper'",
            "!A=1  B='x y' \"/no/such/helper\" credential",
        ] {
            assert_eq!(
                missing_program(v, CMDS).as_deref(),
                Some("/no/such/helper"),
                "{v}"
            );
        }
        assert_eq!(
            missing_program("!'/no/such dir/helper' get", CMDS).as_deref(),
            Some("/no/such dir/helper")
        );
    }

    #[test]
    fn a_helper_that_is_there_or_cannot_be_judged_is_not() {
        for v in [
            "",
            "store",
            "store --file /no/such/file",
            "/bin/sh",
            "!A=1 '/bin/sh' -c x",
            "!gh auth git-credential",
            "!f() { /no/such/helper; }; f",
        ] {
            assert_eq!(missing_program(v, CMDS), None, "{v}");
        }
        assert_eq!(missing_program("nosuch", None), None);
    }

    #[test]
    fn a_name_git_has_no_command_for_is_named() {
        assert_eq!(
            missing_program("nosuch", CMDS).as_deref(),
            Some("git-credential-nosuch")
        );
    }
}
