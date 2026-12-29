//! The release gate on `done --proof`: a row tagged `#security` or `#prod-data` closes only on
//! proof that a release tag carries its merge commit. Merged is not shipped: bnb-platform #1264
//! (admin self-signup) merged and its row was ticked while prod still ran v1.14.0, with
//! `git tag --contains <sha>` empty (lesson bfbef480, 2026-09-16).

use super::*;
use agent_core::forge::remote::git;

/// The row tags whose close needs a release tag, lower-cased, no `#`.
const RELEASE_GATED: [&str; 2] = ["security", "prod-data"];

/// Whether `row` carries a [`RELEASE_GATED`] tag before its marker.
pub(super) fn is_release_gated(row: &str) -> bool {
    let head = row.find("<!--").map_or(row, |i| &row[..i]);
    md::find_hashtags(head)
        .iter()
        .any(|t| RELEASE_GATED.contains(&t.as_str()))
}

/// Whether the parent row `l` (`id` on board `name`) stays open when its last child closes because
/// it is release-gated: a tag ships it, not its children merging. Says so, with the close command.
pub(super) fn held_for_release(l: &str, id: &str, name: &str) -> bool {
    let held = is_release_gated(l) && md::row_id(l).as_deref() == Some(id);
    if held {
        eprintln!(
            "{id} stays open: a #security or #prod-data row closes on the release tag that ships \
             it: notes ptask {name} done {id} --proof 'tag:<release tag> pr:<N>'"
        );
    }
    held
}

/// The value of the first `<key>:<value>` word in a proof stamp.
fn proof_value<'a>(stamp: &'a str, key: &str) -> Option<&'a str> {
    stamp
        .split_whitespace()
        .find_map(|w| w.strip_prefix(key)?.strip_prefix(':'))
        .filter(|v| !v.is_empty())
}

/// Refuse to close a release-gated row on proof that names no release tag holding its merge
/// commit, checked before the edit so a refusal writes nothing. The board's repo checkout comes
/// from the project map; `--unverified` stays open, and says so on the row.
pub(super) fn refuse_unreleased(p: &Profile, name: &str, pick: &Pick, stamp: &str) -> Result<()> {
    let Some((_, content)) = sheet_and_content(p, name)? else {
        return Ok(());
    };
    match find_open(&content, pick) {
        Some(row) if is_release_gated(&row) => check_release_proof(&row, stamp, checkout_of(name)),
        _ => Ok(()),
    }
}

/// The checkout of board `name`'s repo on this machine, None when the map names none here.
pub(super) fn checkout_of(name: &str) -> Option<PathBuf> {
    let reg = project_map::cached()?;
    crate::agent_sheet::project_checkout(&reg, name).map(|(dir, _)| dir)
}

/// The gate itself, kept out of [`refuse_unreleased`] so it is testable without a vault: `row`
/// closes on the `--proof` text `stamp` when it carries no gated tag, or when its `tag:<T>`
/// contains the merge commit (`commit:<sha>`, else the squash commit of `pr:<N>`, either on the
/// default branch) in `checkout`. Only `--proof` comes here: `--unverified` stays open, as for
/// epics, and a `--proof` that merely reads `unverified:` is checked like any other. Tags are read as the checkout last fetched them: a stale set
/// refuses a true claim, never accepts a false one. Each refusal is one line (agent-land reports a
/// failure's last line).
pub(crate) fn check_release_proof(row: &str, stamp: &str, checkout: Option<PathBuf>) -> Result<()> {
    if !is_release_gated(row) {
        return Ok(());
    }
    let Some(dir) = checkout else {
        bail!(
            "a #security or #prod-data row closes on a release tag that contains its merge commit, \
             and this board's repo has no checkout here to check one in: close it where it does"
        );
    };
    let repo = dir.to_string_lossy();
    let commit = merge_commit(&repo, stamp)?;
    let short = git(&repo, &["rev-parse", "--short", &commit]).unwrap_or_else(|| commit.clone());
    let Some(tag) = proof_value(stamp, "tag") else {
        let holding =
            git(&repo, &["tag", "--contains", &commit, "--sort=creatordate"]).unwrap_or_default();
        if let Some(first) = holding.lines().next() {
            bail!(
                "a #security or #prod-data row closes on the release tag that ships it, and --proof \
                 names no tag:<release tag>: {first} contains {short}, so pass --proof 'tag:{first} {stamp}'"
            );
        }
        bail!(
            "a #security or #prod-data row closes on the release tag that ships it, and no tag \
             contains {short} yet (git tag --contains {short} is empty): it is merged, not \
             released; close it with --proof 'tag:<release tag> {stamp}' once a release carries it"
        );
    };
    let tag_ref = format!("refs/tags/{tag}");
    if git(&repo, &["rev-parse", "--verify", "--quiet", &tag_ref]).is_none() {
        bail!("--proof names tag:{tag}, and {repo} has no such tag (git fetch --tags, then close again)");
    }
    if git(&repo, &["merge-base", "--is-ancestor", &commit, &tag_ref]).is_none() {
        bail!("--proof names tag:{tag}, and {tag} does not contain {short}: that release does not ship this row");
    }
    Ok(())
}

/// The merge commit a proof names, as a full sha on the checkout's default branch:
/// `commit:<hex sha>`, else for `pr:<N>` the oldest commit there whose subject ends in `(#<N>)`
/// (the squash merge; a revert or follow-up names its own PR last). A `pr:<owner>/<repo>#<N>`
/// must name a repo one of the checkout's remotes points at.
fn merge_commit(repo: &str, stamp: &str) -> Result<String> {
    let base = agent_core::merge_proof::merge_proof_ref(repo, "", "")
        .with_context(|| format!("{repo} has no default branch to find the merge commit on"))?;
    let sha = match (proof_value(stamp, "commit"), proof_value(stamp, "pr")) {
        (Some(c), _) => {
            if !(7..=40).contains(&c.len()) || !c.bytes().all(|b| b.is_ascii_hexdigit()) {
                bail!("--proof names commit:{c}, and a merge commit is a hex sha of 7 to 40 digits");
            }
            let spec = format!("{c}^{{commit}}");
            git(repo, &["rev-parse", "--verify", "--quiet", "--end-of-options", &spec])
                .with_context(|| {
                    format!("--proof names commit:{c}, and it is not a commit in {repo} (git fetch, then close again)")
                })?
        }
        (None, Some(pr)) => squash_commit(repo, &base, pr)?,
        (None, None) => bail!(
            "a #security or #prod-data row stays open until a release tag ships it, and --proof \
             names no commit:<sha> or pr:<N> to look for: close it with --proof 'tag:<release tag> pr:<N>'"
        ),
    };
    if git(repo, &["merge-base", "--is-ancestor", &sha, &base]).is_none() {
        bail!("--proof names {sha}, and it is not on {base} in {repo}: only a merged commit ships");
    }
    Ok(sha)
}

/// The oldest commit on `base` whose subject ends in `(#<N>)`, for `pr` as `N`, `#N` or
/// `<owner>/<repo>#N`.
fn squash_commit(repo: &str, base: &str, pr: &str) -> Result<String> {
    let (slug, n) = pr.rsplit_once('#').unwrap_or(("", pr));
    if slug.contains('/') && !names_repo(repo, slug) {
        bail!("--proof names pr:{pr}, and no remote of {repo} is {slug}: close it on that repo's board");
    }
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        bail!("--proof names pr:{pr}, and a PR is a number");
    }
    let tail = format!("(#{n})");
    let grep = format!("--grep={tail}");
    let log = git(
        repo,
        &["log", base, "--fixed-strings", &grep, "--format=%H %s"],
    )
    .unwrap_or_default();
    log.lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(_, subject)| subject.trim_end().ends_with(&tail))
        .map(|(sha, _)| sha.to_string())
        .next_back()
        .with_context(|| {
            format!(
                "pr:{n} has no squash commit on {base} in {repo}: pass --proof with commit:<sha>"
            )
        })
}

/// Whether a remote of the repo at `repo` points at `slug` (`owner/repo`, case folded).
fn names_repo(repo: &str, slug: &str) -> bool {
    let want = slug.to_lowercase();
    let remotes = git(repo, &["remote"]).unwrap_or_default();
    remotes.split_whitespace().any(|r| {
        git(repo, &["remote", "get-url", r]).is_some_and(|url| {
            let url = url.trim().trim_end_matches('/').to_lowercase();
            let url = url.strip_suffix(".git").unwrap_or(&url);
            url.ends_with(&format!("/{want}")) || url.ends_with(&format!(":{want}"))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// A repo under the temp dir with one commit per subject, the first tagged v1.0.0.
    fn repo(tag: &str, subjects: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "release-proof-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            let ok = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "tag.gpgsign=false",
                ])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        run(&["init", "-q", "-b", "main"]);
        for (i, s) in subjects.iter().enumerate() {
            run(&["commit", "-q", "--allow-empty", "-m", s]);
            if i == 0 {
                run(&["tag", "v1.0.0"]);
            }
        }
        // The default branch as a fetched clone has it, which `pr:<N>` is looked up on.
        run(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        dir
    }

    fn sha(dir: &Path, rev: &str) -> String {
        git(&dir.to_string_lossy(), &["rev-parse", rev]).unwrap()
    }

    const ROW: &str = "- [ ] fix(auth): block admin role on signup #security <!-- id:pmp-1 -->";

    #[test]
    fn a_security_row_merged_but_in_no_tag_is_refused_and_names_the_missing_tag() {
        // NEGATIVE CONTROL: before this, `done --proof pr:1264` closed it while no tag held it.
        let dir = repo("untagged", &["init", "block admin role on signup (#1264)"]);
        let head = sha(&dir, "HEAD");
        for stamp in [
            format!("pr:1264 commit:{}", &head[..12]),
            "pr:1264".to_string(),
        ] {
            let e = check_release_proof(ROW, &stamp, Some(dir.clone()))
                .unwrap_err()
                .to_string();
            assert!(e.contains("git tag --contains"), "{e}");
            assert!(e.contains("tag:<release tag>"), "{e}");
        }
        // A tag that does not contain it is refused by name too.
        let stamp = format!("tag:v1.0.0 pr:1264 commit:{head}");
        let e = check_release_proof(ROW, &stamp, Some(dir.clone()))
            .unwrap_err()
            .to_string();
        assert!(e.contains("v1.0.0 does not contain"), "{e}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_prod_data_row_closes_on_a_tag_that_contains_its_merge_commit() {
        let dir = repo("tagged", &["init", "drop stale rows (#7)"]);
        let r = dir.to_string_lossy().to_string();
        git(&r, &["tag", "v1.1.0"]).unwrap();
        let row = "- [ ] fix(db): drop stale rows #prod-data <!-- id:pmp-2 -->";
        let head = sha(&dir, "HEAD");
        // Without the tag it says which one to name.
        let e = check_release_proof(row, "pr:7", Some(dir.clone()))
            .unwrap_err()
            .to_string();
        assert!(e.contains("tag:v1.1.0 pr:7"), "{e}");
        for stamp in [
            format!("tag:v1.1.0 pr:7 commit:{}", &head[..12]),
            "tag:v1.1.0 pr:7".into(),
        ] {
            assert!(
                check_release_proof(row, &stamp, Some(dir.clone())).is_ok(),
                "{stamp}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pr_resolves_to_its_own_squash_commit_and_a_loose_proof_is_refused() {
        let dir = repo(
            "revert",
            &["init", "fix auth (#12)", "Revert \"fix auth (#12)\" (#15)"],
        );
        let r = dir.to_string_lossy().to_string();
        git(&r, &["tag", "v1.1.0", "HEAD~1"]).unwrap();
        // The revert names #12 too; the squash is the commit whose subject ends in it.
        assert!(check_release_proof(ROW, "tag:v1.1.0 pr:12", Some(dir.clone())).is_ok());
        for loose in [
            "tag:v1.0.0 commit:v1.0.0",
            "tag:v1.1.0 commit:--all",
            "unverified: shipped",
            "tag:v1.1.0 pr:other/repo#12",
        ] {
            assert!(
                check_release_proof(ROW, loose, Some(dir.clone())).is_err(),
                "{loose}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_gated_rows_need_a_tag() {
        assert!(check_release_proof("- [ ] fix(ui): a bug", "pr:1", None).is_ok());
        assert!(check_release_proof("- [ ] x <!-- #security -->", "pr:1", None).is_ok());
        let e = check_release_proof(ROW, "pr:1", None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("no checkout"), "{e}");
    }
}
