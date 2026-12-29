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
/// closes on `stamp` when it carries no gated tag, when the stamp is `unverified:`, or when its
/// `tag:<T>` contains the merge commit (`commit:<sha>`, else the squash commit of `pr:<N>` on the
/// default branch) in `checkout`. Tags are read as the checkout last fetched them: a stale set
/// refuses a true claim, never accepts a false one. Each refusal is one line (agent-land reports a
/// failure's last line).
pub(crate) fn check_release_proof(row: &str, stamp: &str, checkout: Option<PathBuf>) -> Result<()> {
    if !is_release_gated(row) || stamp.starts_with("unverified:") {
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

/// The merge commit a proof names: `commit:<sha>`, else the squash commit on the default branch
/// whose subject ends in `(#<N>)` for `pr:<N>`, as a full sha.
fn merge_commit(repo: &str, stamp: &str) -> Result<String> {
    if let Some(c) = proof_value(stamp, "commit") {
        let spec = format!("{c}^{{commit}}");
        return git(repo, &["rev-parse", "--verify", "--quiet", &spec])
            .with_context(|| format!("--proof names commit:{c}, and it is not a commit in {repo} (git fetch, then close again)"));
    }
    let Some(pr) = proof_value(stamp, "pr") else {
        bail!(
            "a #security or #prod-data row closes on a release tag that contains its merge commit: \
             --proof names neither commit:<sha> nor pr:<N>, so there is no commit to look for"
        );
    };
    let n = pr.rsplit('#').next().unwrap_or(pr);
    let base = agent_core::merge_proof::merge_proof_ref(repo, "", "")
        .with_context(|| format!("{repo} has no default branch to find pr:{n} on"))?;
    let grep = format!("--grep=(#{n})");
    git(
        repo,
        &["log", &base, "--fixed-strings", &grep, "--format=%H", "-n1"],
    )
    .filter(|s| !s.is_empty())
    .with_context(|| {
        format!("pr:{n} has no merge commit on {base} in {repo}: pass --proof with commit:<sha>")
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
    fn only_gated_rows_need_a_tag_and_unverified_stays_open() {
        assert!(check_release_proof("- [ ] fix(ui): a bug", "pr:1", None).is_ok());
        assert!(check_release_proof("- [ ] x <!-- #security -->", "pr:1", None).is_ok());
        assert!(check_release_proof(ROW, "unverified: hotfixed on prod by hand", None).is_ok());
        let e = check_release_proof(ROW, "pr:1", None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("no checkout"), "{e}");
    }
}
