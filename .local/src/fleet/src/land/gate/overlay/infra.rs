//! A public PR that deletes a command home-config still runs waits for the home-config change (ar-13224).
//! Why: #8108 deleted `.local/bin/git-credential-forgejo` while the fleet-worker role wrote that path into every Forgejo
//! clone's git config, so each fetch on a worker failed from the pull on and fleet-roster-fetch.service with it
//! (2027-01-01). #7570 had deleted `.config/shared-hooks/project-name.sh` under the same role a day before. `calls` read
//! the private repo only. home-config is no stowed half of this repo: its roles and units run on the fleet's hosts from
//! its own Forgejo default branch, so that branch is read here, by `git grep` in the checkout the project map names, and
//! only when the landing deletes a command.

use agent_core::forge::remote::git_cmd;

use super::calls::{calls, is_doc, shell};
use super::{cut, die, fail, git, Conf, Ctx, Gate};

/// The home-config checkout and the ref its roles ship from (`<remote>/<branch>`); None when the map names no checkout.
pub type Checkout = Box<dyn Fn() -> Option<(String, String)>>;

/// [`Checkout`] as the roster readers resolve it, so one place knows which remote is canonical.
pub(super) fn checkout() -> Option<(String, String)> {
    let hc = crate::hosts::inventory_repo()?;
    let rf = crate::hosts::roster_ref(&hc)?;
    Some((hc, rf))
}

/// Refuses while home-config calls a CHANGED command path that neither the tree that lands, LANDED, nor private main,
/// PRIVATE, has. Its branch is fetched live, else read as last fetched with a line saying so, as private main is. No
/// checkout, or one that cannot be read, refuses: it never passes unchecked.
pub(super) fn held(
    c: &Ctx,
    conf: &Conf,
    changed: &[String],
    (landed, private): (&str, &str),
) -> Gate {
    let has = |dir: &str, rev: &str, p: &str| {
        git(&["-C", dir, "cat-file", "-e", &format!("{rev}:{p}")]).is_ok()
    };
    let lost: Vec<&str> = changed
        .iter()
        .map(String::as_str)
        .filter(|p| !has(&conf.dir, landed, p) && !has(&conf.private, private, p))
        .collect();
    if lost.is_empty() {
        return Ok(());
    }
    let pr = &c.pr;
    let Some((hc, rf)) = (conf.home_config)() else {
        // gate: al-overlay-gate
        return die(format!("overlay: #{pr} deletes {} and the project map names no home-config checkout here to read for callers; land it from a machine that has one", lost.join(", ")));
    };
    let fetched = crate::hosts::fetch_into(&hc, &rf, conf.fetch_timeout);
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
            "overlay: home-config {} calls none of the {} command(s) #{pr} deletes",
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
fn callers(hc: &str, rev: &str, lost: &[&str]) -> Gate<Vec<String>> {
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
                .map(|p| format!("  home-config {rel} runs {p}")),
        );
    }
    Ok(out)
}

/// The files of REV that hold the file name of a LOST path anywhere, which [`runs`] then reads line by line.
fn naming(hc: &str, rev: &str, lost: &[&str]) -> Gate<Vec<String>> {
    let mut args = vec!["grep", "-z", "-l", "-I", "-F"];
    for p in lost {
        args.extend(["-e", name(p)]);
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

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether LINE runs PATH: by its whole path in any file, and by its bare name in a shell script (BY_NAME), which finds a
/// `.local/bin` command on PATH; a lib, a hook or a tool's own script is only ever named by path. A `//` line is a
/// comment in the configs that have them, and a `raw/commit/<sha>` URL reads a pinned tree, which a deletion never moves.
fn runs(line: &str, path: &str, by_name: bool) -> bool {
    if line.trim_start().starts_with("//") || line.contains("/raw/commit/") {
        return false;
    }
    calls(line, path, false)
        || by_name && path.starts_with(".local/bin/") && calls(line, name(path), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOOL: &str = ".local/bin/git-credential-forgejo";

    #[test]
    fn a_whole_path_is_a_call_in_any_file_and_a_bare_name_only_in_a_shell_script() {
        // The line ar-13224 was: a role's yaml naming the helper by path.
        let role = "      '{{ ansible_env.HOME }}/.dotfiles/.local/bin/git-credential-forgejo'";
        assert!(runs(role, TOOL, false));
        assert!(runs("git-credential-forgejo get", TOOL, true));
        assert!(!runs("name: git-credential-forgejo", TOOL, false));
        // A lib is sourced by path, so its bare name in a script is another file.
        assert!(!runs(". ./prom.sh", ".local/lib/prom.sh", true));
        assert!(runs(". ~/.local/lib/prom.sh", ".local/lib/prom.sh", true));
    }

    #[test]
    fn a_comment_a_longer_name_and_a_pinned_url_are_no_call() {
        for line in [
            "# dotfiles .local/bin/git-credential-forgejo, the one helper",
            "// from ~/.dotfiles/.local/bin/git-credential-forgejo",
            "  - .local/bin/git-credential-forgejo-old",
            "curl https://git/o/.dotfiles/raw/commit/$SHA/.local/bin/git-credential-forgejo",
        ] {
            assert!(!runs(line, TOOL, true), "{line}");
        }
    }
}
