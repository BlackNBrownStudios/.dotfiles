//! A public PR that deletes a file home-config still runs waits for the home-config change (ar-13224).
//! Why: #8108 deleted `.local/bin/git-credential-forgejo` while the fleet-worker role wrote that path into every Forgejo
//! clone's git config, so each fetch on a worker failed from the pull on and fleet-roster-fetch.service with it
//! (2027-01-01). #7570 had deleted `.config/shared-hooks/project-name.sh` under the same role a day before. `calls` read
//! the private repo only. home-config is no stowed half of this repo: its roles and units run on the fleet's hosts from
//! its own Forgejo default branch, so that branch is read here, by `git grep` in the checkout the project map names, and
//! only when the landing deletes a file. Any file counts, not only a command: the same role runs
//! `.dotfiles/tests/bootstrap.sh`, which no command dir holds, and others enable stowed units (ar-13441). A file reached
//! with no whole path on the line (a variable for the checkout, a `cd` into it, its directory alone) is not seen.

use agent_core::forge::remote::git_cmd;
use agent_core::names::basename;

use super::calls::{calls, is_doc, shell, SCRIPTS};
use super::{cut, die, fail, git, Conf, Ctx, Gate};

/// The home-config checkout and the ref its roles ship from (`<remote>/<branch>`); None when the map names no checkout.
pub type Checkout = Box<dyn Fn() -> Option<(String, String)>>;

/// [`Checkout`] as the roster readers resolve it, so one place knows which remote is canonical.
pub(super) fn checkout() -> Option<(String, String)> {
    let hc = fleet_store::hosts::inventory_repo()?;
    let rf = fleet_store::hosts::roster_ref(&hc)?;
    Some((hc, rf))
}

/// The dir on PATH, whose files a shell script runs by bare name.
const BIN: &str = ".local/bin/";

/// A file the landing deletes.
struct Lost<'a> {
    path: &'a str,
    /// Whether `$HOME` loses it too: a stowed file (one under SCRIPTS) the private repo does not have either. Any other
    /// file is gone from the public checkout alone, so only its `.dotfiles/` path names it.
    home: bool,
}

/// Refuses while home-config calls a file of GONE, the paths the landing deletes, with PRIVATE the private main whose
/// file of the same path still serves `$HOME`. Its branch is fetched live, else read as last fetched with a line
/// saying so, as private main is. No checkout, or one that cannot be read, refuses: it never passes unchecked.
pub(super) fn held(c: &Ctx, conf: &Conf, gone: &[String], private: &str) -> Gate {
    let kept = |p: &str| {
        git(&[
            "-C",
            &conf.private,
            "cat-file",
            "-e",
            &format!("{private}:{p}"),
        ])
        .is_ok()
    };
    let lost: Vec<Lost> = gone
        .iter()
        .map(|path| Lost {
            path,
            home: SCRIPTS.iter().any(|d| path.starts_with(d)) && !kept(path),
        })
        .collect();
    if lost.is_empty() {
        return Ok(());
    }
    let pr = &c.pr;
    let Some((hc, rf)) = (conf.home_config)() else {
        // gate: al-overlay-gate
        return die(format!("overlay: #{pr} deletes {} file(s) and the project map names no home-config checkout here to read for callers; land it from a machine that has one", gone.len()));
    };
    let fetched = fleet_store::hosts::fetch_into(&hc, &rf, conf.fetch_timeout);
    // gate: none
    let rev = git(&[
        "-C",
        &hc,
        "rev-parse",
        "--verify",
        &format!("{rf}^{{commit}}"),
    ])
    .or_else(|e| fail("overlay", format!("reading {rf} in {hc}: {e}")))?;
    if !fetched {
        conf.say(format!(
            "overlay: fetching {rf} in {hc} failed, so the gate reads it as last fetched, {}",
            cut(&rev)
        ));
    }
    let found = callers(&hc, &rev, &lost)?;
    if found.is_empty() {
        conf.say(format!(
            "overlay: home-config {} calls none of the {} file(s) #{pr} deletes",
            cut(&rev),
            lost.len()
        ));
        return Ok(());
    }
    // gate: al-overlay-gate
    die(format!(
        "overlay: #{pr} deletes what home-config {} still runs:\n{}\nland the home-config change that stops calling it first, then re-run. When that change needs a command this PR adds, land the addition in a PR of its own before it, and this deletion after.",
        cut(&rev),
        found.join("\n")
    ))
}

/// One line for each file of REV in the checkout HC that calls a LOST path.
fn callers(hc: &str, rev: &str, lost: &[Lost]) -> Gate<Vec<String>> {
    let mut out = Vec::new();
    for rel in naming(hc, rev, lost)? {
        if is_doc(&rel) {
            continue;
        }
        // gate: none
        let text = git(&["-C", hc, "show", &format!("{rev}:{rel}")])
            .or_else(|e| fail("overlay", format!("reading home-config {rel}: {e}")))?;
        let by_name = shell(&rel, &text);
        out.extend(
            lost.iter()
                .filter(|p| text.lines().any(|l| runs(l, p, by_name)))
                .map(|p| format!("  home-config {rel} runs {}", p.path)),
        );
    }
    Ok(out)
}

/// The files of REV that hold a LOST path as [`runs`] can find it (a `.local/bin` command by its file name) anywhere, each then read line by line.
fn naming(hc: &str, rev: &str, lost: &[Lost]) -> Gate<Vec<String>> {
    let names: Vec<String> = lost
        .iter()
        .map(|p| match p.home {
            true if p.path.starts_with(BIN) => basename(p.path).to_string(),
            true => p.path.to_string(),
            false => checkout_path(p.path),
        })
        .collect();
    let mut args = vec!["grep", "-z", "-l", "-I", "-F"];
    for n in &names {
        args.extend(["-e", n.as_str()]);
    }
    args.extend([rev, "--"]);
    let why = match fleet_base::output(&mut git_cmd(hc, &args)) {
        // 1 is git grep's "no line matches".
        Ok(o) if matches!(o.status.code(), Some(0 | 1)) => {
            let head = format!("{rev}:");
            return Ok(String::from_utf8_lossy(&o.stdout)
                .split('\0')
                .filter_map(|f| f.strip_prefix(&head))
                .map(str::to_string)
                .collect());
        }
        Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_string(),
        Err(e) => e.to_string(),
    };
    // gate: none
    fail(
        "overlay",
        format!("searching home-config for callers: {why}"),
    )
}

/// PATH as home-config names it in the public checkout (`$HOME/.dotfiles/<path>`).
fn checkout_path(path: &str) -> String {
    format!(".dotfiles/{path}")
}

/// Whether LINE runs LOST: by its `.dotfiles/` path in any file, and one `$HOME` loses too by its whole path in any file
/// or its bare name in a shell script (BY_NAME), which finds a `.local/bin` command on PATH; a lib, a hook or a tool's
/// own script is only ever named by path. A `//` line is a comment in the configs that have them, and a
/// `raw/commit/<sha>` URL reads a pinned tree, which a deletion never moves.
fn runs(line: &str, lost: &Lost, by_name: bool) -> bool {
    if line.trim_start().starts_with("//") || line.contains("/raw/commit/") {
        return false;
    }
    let path = lost.path;
    if !lost.home {
        return calls(line, &checkout_path(path), false);
    }
    calls(line, path, false)
        || by_name && path.starts_with(BIN) && calls(line, basename(path), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOOL: Lost = home(".local/bin/git-credential-forgejo");

    const fn home(path: &str) -> Lost<'_> {
        Lost { path, home: true }
    }

    #[test]
    fn a_whole_path_is_a_call_in_any_file_and_a_bare_name_only_in_a_shell_script() {
        // The line ar-13224 was: a role's yaml naming the helper by path.
        let role = "      '{{ ansible_env.HOME }}/.dotfiles/.local/bin/git-credential-forgejo'";
        assert!(runs(role, &TOOL, false));
        assert!(runs("git-credential-forgejo get", &TOOL, true));
        assert!(!runs("name: git-credential-forgejo", &TOOL, false));
        // A lib is sourced by path, so its bare name in a script is another file.
        assert!(!runs(". ./prom.sh", &home(".local/lib/prom.sh"), true));
        assert!(runs(
            ". ~/.local/lib/prom.sh",
            &home(".local/lib/prom.sh"),
            true
        ));
    }

    #[test]
    fn a_comment_a_longer_name_and_a_pinned_url_are_no_call() {
        for line in [
            "# dotfiles .local/bin/git-credential-forgejo, the one helper",
            "// from ~/.dotfiles/.local/bin/git-credential-forgejo",
            "  - .local/bin/git-credential-forgejo-old",
            "curl https://git/o/.dotfiles/raw/commit/$SHA/.local/bin/git-credential-forgejo",
        ] {
            assert!(!runs(line, &TOOL, true), "{line}");
        }
    }

    #[test]
    fn a_file_only_the_checkout_loses_is_named_by_its_dotfiles_path_alone() {
        // ar-13441: the fleet-worker role runs the harness script from the checkout.
        let harness = Lost {
            path: "tests/bootstrap.sh",
            home: false,
        };
        let role = "  command: \"{{ ansible_env.HOME }}/.dotfiles/tests/bootstrap.sh\"";
        assert!(runs(role, &harness, false));
        for other in [
            "run: tests/bootstrap.sh",
            "~/.dotfiles-private/tests/bootstrap.sh",
            "bootstrap.sh --all",
            "~/.dotfiles/tests/bootstrap.sh.bak",
        ] {
            assert!(!runs(other, &harness, true), "{other}");
        }
    }
}
