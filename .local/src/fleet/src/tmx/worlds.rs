//! Which tmux world a directory, a session or an agent belongs to: the one reader of the world
//! manifests (.config/tmux-servers/*.conf). On PATH as `tmux-world`:
//!
//!   tmux-world route <dir>     "<world> <session>" for that directory; world `here` when no
//!                              manifest claims it
//!   tmux-world agents          the world every worktree session lives on (`@agents`); empty if none
//!   tmux-world session <name>  the world that declares that session; rc 1 if none does
//!   tmux-world rows            "<world> <session> <dir>" for every session the manifests declare
//!
//! It reads the manifests and never asks tmux: the question is where something BELONGS, and the
//! answer must be the same whether that world is up, down or was never booted on this machine.
//! Which world gets what, and how to add a repo: .config/tmux-servers/README.md.

use fleet_base::var;
use std::path::{Path, PathBuf};

/// The manifests' folder: TMUX_SERVERS_DIR, else ~/.config/tmux-servers.
pub fn dir() -> PathBuf {
    match fleet_base::env_set("TMUX_SERVERS_DIR") {
        Some(d) => d.into(),
        None => Path::new(&var("HOME")).join(".config/tmux-servers"),
    }
}

/// One world's manifest path.
pub fn manifest(world: &str) -> PathBuf {
    dir().join(format!("{world}.conf"))
}

/// A line as `read -r a b rest` splits it: two words, then the rest with its outer blanks cut.
pub fn split3(line: &str) -> (&str, &str, &str) {
    let mut rest = line.trim();
    let mut word = || {
        let w = rest.split_whitespace().next().unwrap_or("");
        rest = rest[w.len()..].trim_start();
        w
    };
    let (a, b) = (word(), word());
    (a, b, rest)
}

/// `~` at the head of a manifest dir is $HOME (`${dir/#\~/$HOME}`).
pub fn expand(dir: &str) -> String {
    match dir.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", var("HOME")),
        None => dir.into(),
    }
}

/// Whether THIS machine opts out of `name`: $MANIFEST_DIR/hidden, one world per line, `#` comments.
/// It is machine-local: stow links the manifests one file at a time, so a file the repo does not
/// have stays on this machine. A hidden world is not listed, refuses hop/root/goto and declares
/// nothing here, so what it names opens where you are.
pub fn hidden(name: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(dir().join("hidden")) else {
        return false;
    };
    text.lines().any(|l| {
        let l: String = l
            .split('#')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        l == name
    })
}

/// Every `*.conf` in the folder, hidden worlds included, in glob order: (world, manifest).
fn all_files() -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            let w = n.strip_suffix(".conf").filter(|_| !n.starts_with('.'))?;
            std::fs::File::open(e.path()).ok()?;
            Some((w.to_string(), e.path()))
        })
        .collect();
    v.sort();
    v
}

/// (world, manifest) for each world this machine has not hidden.
pub fn files() -> Vec<(String, PathBuf)> {
    all_files()
        .into_iter()
        .filter(|(w, _)| !hidden(w))
        .collect()
}

/// A manifest's session and window lines as written: (name, dir, command). `~` stays unexpanded.
pub fn entries(manifest: &Path) -> Vec<(String, String, String)> {
    std::fs::read_to_string(manifest)
        .unwrap_or_default()
        .lines()
        .map(split3)
        .filter(|(n, _, _)| !(n.is_empty() || n.starts_with('#') || n.starts_with('@')))
        .map(|(n, d, c)| (n.into(), d.into(), c.into()))
        .collect()
}

/// (session, manifest) for every session any manifest declares, hidden worlds included: a name the
/// human works in is never a disposable session, wherever it is declared. `?name` is declared on
/// demand, `name:window` declares a window of session name.
pub fn declared() -> Vec<(String, PathBuf)> {
    let mut v = Vec::new();
    for (_, f) in all_files() {
        for (n, _, _) in entries(&f) {
            let n = n.strip_prefix('?').unwrap_or(&n);
            v.push((n.split(':').next().unwrap_or("").to_string(), f.clone()));
        }
    }
    v
}

/// The manifest that declares session `name`, None when none does (`tmux-close protected`).
pub fn protected(name: &str) -> Option<PathBuf> {
    declared()
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, f)| f)
}

/// (world, session, dir) for every session the manifests declare, booted or on demand (`?name`). A
/// `session:window` line adds a window and owns no directory.
pub fn rows() -> Vec<(String, String, String)> {
    let mut v = Vec::new();
    for (w, f) in files() {
        for (n, d, _) in entries(&f) {
            if n.contains(':') || d.is_empty() {
                continue;
            }
            let d = expand(&d);
            let d = d.strip_suffix('/').unwrap_or(&d).to_string();
            v.push((w.clone(), n.strip_prefix('?').unwrap_or(&n).into(), d));
        }
    }
    v
}

/// (world, dir) for each `@<key> [dir]` line; dir may be empty.
fn directive(key: &str) -> Vec<(String, String)> {
    let at = format!("@{key}");
    let mut v = Vec::new();
    for (w, f) in files() {
        for (k, d, _) in std::fs::read_to_string(&f)
            .unwrap_or_default()
            .lines()
            .map(split3)
        {
            if k == at {
                let d = expand(d);
                v.push((w.clone(), d.strip_suffix('/').unwrap_or(&d).to_string()));
            }
        }
    }
    v
}

/// The world that declares `@agents`, empty when this machine hid it.
pub fn agents() -> String {
    directive("agents")
        .into_iter()
        .next()
        .map(|(w, _)| w)
        .unwrap_or_default()
}

/// (world, session) for a directory a manifest names.
pub fn of_dir(dir: &str) -> Option<(String, String)> {
    let dir = dir.strip_suffix('/').unwrap_or(dir);
    rows()
        .into_iter()
        .find(|(_, _, d)| d == dir)
        .map(|(w, n, _)| (w, n))
}

/// The world that declares session `name`.
pub fn of_session(name: &str) -> Option<String> {
    rows()
        .into_iter()
        .find(|(_, n, _)| n == name)
        .map(|(w, _, _)| w)
}

/// The world for a directory no manifest names: the `@repos <dir>` line that encloses it, deepest
/// first, else the bare `@repos` line, else nothing.
fn of_repo(dir: &str) -> String {
    let dir = dir.strip_suffix('/').unwrap_or(dir);
    let (mut best, mut depth, mut fallback) = (String::new(), None, String::new());
    for (w, scope) in directive("repos") {
        if scope.is_empty() {
            if fallback.is_empty() {
                fallback = w;
            }
        } else if format!("{dir}/").starts_with(&format!("{scope}/"))
            && depth.is_none_or(|d| scope.len() > d)
        {
            best = w;
            depth = Some(scope.len());
        }
    }
    if best.is_empty() {
        fallback
    } else {
        best
    }
}

/// The tmux session name a directory carries: its basename, one leading dot stripped (`~/.dotfiles`
/// is the project `dotfiles` everywhere), then any other dot folded to `_`, since tmux reads a dot in a
/// target as a pane separator.
pub fn session_name(dir: &str) -> String {
    let t = dir.trim_end_matches('/');
    let base = if t.is_empty() && !dir.is_empty() {
        "/"
    } else {
        agent_core::names::basename(t)
    };
    base.strip_prefix('.').unwrap_or(base).replace('.', "_")
}

/// (world, session) for a directory. The one rule:
///   a directory a manifest names  -> that world, under the manifest's session name
///   a linked worktree             -> the `@agents` world, whichever repo it was cut from
///   any other directory           -> the `@repos` world
///   none of those                 -> `here`, the caller's own world
pub fn route(dir: &str) -> (String, String) {
    let dir = dir.strip_suffix('/').unwrap_or(dir);
    if let Some(hit) = of_dir(dir) {
        return hit;
    }
    let world = if agent_core::forge::remote::is_linked_checkout(dir) {
        agents()
    } else {
        of_repo(dir)
    };
    (
        if world.is_empty() {
            "here".into()
        } else {
            world
        },
        session_name(dir),
    )
}

/// `tmux-world`'s verbs.
pub fn run(args: &[String]) -> i32 {
    let a = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    match (a(0), a(1)) {
        ("route", d) if !d.is_empty() => {
            let (w, s) = route(d);
            println!("{w} {s}");
            0
        }
        ("agents", _) => {
            println!("{}", agents());
            0
        }
        ("session", n) if !n.is_empty() => match of_session(n) {
            Some(w) => {
                println!("{w}");
                0
            }
            None => 1,
        },
        ("rows", _) => {
            for (w, n, d) in rows() {
                println!("{w} {n} {d}");
            }
            0
        }
        _ => {
            eprintln!("usage: tmux-world route <dir> | agents | session <name> | rows");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{calls::Script, write, Scratch};

    fn world(s: &Script, d: &Scratch) {
        s.env("TMUX_SERVERS_DIR", &d.0.display().to_string())
            .env("HOME", "/h");
        write(&d.0.join("hub.conf"), "# c\nhub ~/.notes  nvim  x\n?dotfiles ~/.dotfiles/\nhub:board ~/hc exec hub\n@repos ~/dev/bnb\n");
        write(&d.0.join("lab.conf"), "?lab ~/lab\n@agents\n@repos\n");
        write(&d.0.join("work.conf"), "w ~/w\n");
        write(&d.0.join("hidden"), " work # not here\n");
    }

    #[test]
    fn rows_skip_windows_and_hidden_worlds_and_expand_home() {
        let (s, d) = (Script::new(), Scratch::new("w"));
        world(&s, &d);
        let r = rows();
        assert_eq!(r[0], ("hub".into(), "hub".into(), "/h/.notes".into()));
        assert_eq!(
            r[1],
            ("hub".into(), "dotfiles".into(), "/h/.dotfiles".into())
        );
        assert_eq!(r.len(), 3, "{r:?}");
        assert!(hidden("work") && !hidden("hub"));
        assert_eq!(
            protected("w").unwrap(),
            d.0.join("work.conf"),
            "a hidden world still declares"
        );
        assert!(declared().iter().any(|(n, _)| n == "hub") && protected("board").is_none());
        assert_eq!(agents(), "lab");
        assert_eq!(of_session("lab").as_deref(), Some("lab"));
        assert_eq!(
            of_dir("/h/.dotfiles/"),
            Some(("hub".into(), "dotfiles".into()))
        );
    }

    #[test]
    fn the_deepest_repos_scope_wins_and_a_bare_one_catches_the_rest() {
        let (s, d) = (Script::new(), Scratch::new("r"));
        world(&s, &d);
        assert_eq!(of_repo("/h/dev/bnb/x"), "hub");
        assert_eq!(of_repo("/h/dev/other"), "lab");
        assert_eq!(
            of_repo("/h/dev/bnbx"),
            "lab",
            "a scope is a whole path segment"
        );
    }

    #[test]
    fn a_session_name_strips_one_dot_and_folds_the_rest() {
        assert_eq!(session_name("/h/.dotfiles"), "dotfiles");
        assert_eq!(session_name("/h/a.b.c/"), "a_b_c");
        assert_eq!(session_name("/"), "/");
    }

    #[test]
    fn a_line_splits_as_read_does() {
        assert_eq!(split3("  a\tb  c  d "), ("a", "b", "c  d"));
        assert_eq!(split3("a"), ("a", "", ""));
    }
}
