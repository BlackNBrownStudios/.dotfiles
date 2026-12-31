//! `files` and `gh-files`: the paths a PR changes.

use super::{failed, fetch, lines, pr_dir, ref_forgejo, said, Sys};
use crate::ask::sys::Ran;

/// Every path PR N of REPO changes, a rename's old path too, one a line; with --lines
/// each as `<lines added and deleted> TAB <path>` (`-` when the forge or git gives no count, a binary
/// file). Read on the PR's own forge (over the checkout given, else [`pr_dir`]'s): Forgejo's API when
/// its repo there is exactly REPO (or REPO is that HOST/OWNER/REPO), else [`gh_files`]. The forge answers a ref no remote names with
/// the repo the checkout lands on, where the same number is another PR, whose files would lock the
/// wrong paths; asked of GitHub alone, a home-config PR was a 404 and its item locked by task text
/// (ar-11166). A failure's reason is on stderr for Forgejo, on stdout for GitHub. One try at a proxy
/// refusal: fleet-dispatch reads a list per open PR in one pass and keeps the last one it had
/// (dispatch/locks.rs). ARGS: `[--lines] <owner/repo> <N> [checkout] [remote]`.
pub(super) fn files(sys: &Sys, args: &[&str]) -> Ran {
    let with = args.first() == Some(&"--lines");
    let args = &args[usize::from(with)..];
    let (repo, n) = (args[0], args[1]);
    let given = args.get(2).copied().unwrap_or("");
    let remote = args.get(3).copied().unwrap_or("");
    let r = format!("{repo}#{n}");
    let checkout = if given.is_empty() {
        pr_dir(sys, &r, "")
    } else {
        given.to_string()
    };
    match ref_forgejo(sys, &r, &checkout) {
        Ok(fj) if fj == repo || fj.split_once('/').map(|(_, p)| p) == Some(repo) => {
            forgejo(&fj, n, with)
        }
        Ok(_) | Err(1) => gh_files(
            sys,
            Req {
                with,
                repo,
                n,
                checkout: &checkout,
                remote,
            },
        ),
        Err(rc) => failed(
            1,
            &format!("the forge of {r} could not be told (ref-forge rc {rc})"),
        ),
    }
}

/// The paths of Forgejo PR N of FJ (`HOST/OWNER/REPO`), read once (no retry at a proxy refusal).
fn forgejo(fj: &str, n: &str, with: bool) -> Ran {
    let mut c = match crate::forge::client_for(fj, "") {
        Ok(c) => c,
        Err(f) => return failed(f.rc, f.err.trim_end()),
    };
    c.gate_tries = 1;
    let got = if with {
        c.pr_file_lines(fj, n).map(|all| {
            all.into_iter()
                .map(|(count, path)| {
                    format!("{}\t{path}", count.map_or("-".into(), |c| c.to_string()))
                })
                .collect::<Vec<_>>()
        })
    } else {
        c.pr_files(fj, n)
    };
    match got {
        Ok(all) => said(0, lines(&all)),
        Err(f) => failed(f.rc, f.err.trim_end()),
    }
}

/// One GitHub PR whose paths are read: REPO#N, WITH its line counts or not, and the CHECKOUT and
/// REMOTE a diff too big for GitHub to list is read from.
#[derive(Clone, Copy)]
pub(super) struct Req<'a> {
    pub with: bool,
    pub repo: &'a str,
    pub n: &'a str,
    pub checkout: &'a str,
    pub remote: &'a str,
}

/// The most files GitHub lists for a PR: it stops there with no error.
const GH_FILES_CAP: usize = 3000; // limit(fact): GitHub's pulls/N/files API

/// gh-files: the paths of GitHub PR N of REPO, as [`files`] prints them. A diff too big for
/// GitHub to list (its `not_available` error, or a list as long as its cap, which would hide the
/// rest from a merge gate) is read from CHECKOUT's git between the PR's base and head, fetched from
/// REMOTE (origin when empty). Every failure says why on stdout.
pub(super) fn gh_files(sys: &Sys, req: Req) -> Ran {
    let Req { with, repo, n, .. } = req;
    let pre = if with {
        "(.additions + .deletions | tostring) + \"\\t\""
    } else {
        "\"\""
    };
    let jq =
        format!(".[] | ({pre}) as $p | $p + .filename, (.previous_filename // empty | $p + .)");
    let path = format!("repos/{repo}/pulls/{n}/files");
    // stdout only: gh's stderr carries a hint even on success, and on a failure the API's error body is on stdout.
    let r = sys.run(&["gh", "api", &path, "--paginate", "--jq", &jq]);
    let out = r.out.trim_end_matches('\n');
    // A rename prints two lines, so a list under the cap in lines is whole.
    let capped = r.ok() && out.lines().count() >= GH_FILES_CAP;
    if r.ok() && !capped {
        let end = if out.is_empty() { "" } else { "\n" };
        return said(0, format!("{out}{end}"));
    }
    if out.is_empty() {
        return said(
            1,
            format!("gh api failed for {repo}#{n} with no error body on stdout\n"),
        );
    }
    if !capped && !out.contains("not_available") {
        return said(1, format!("{out}\n"));
    }
    let remote = if req.remote.is_empty() {
        "origin"
    } else {
        req.remote
    };
    match from_git(sys, Req { remote, ..req }) {
        Ok(all) => said(0, lines(&all)),
        Err(why) => said(
            1,
            format!("the diff of {repo}#{n} is too big for GitHub to list{why}\n"),
        ),
    }
}

/// The base and head commits of PR N, as gh reads them, or the end of the sentence that says why not.
fn base_head(sys: &Sys, req: Req) -> Result<(String, String), String> {
    let q = ".baseRefOid + \" \" + .headRefOid";
    let fields = "baseRefOid,headRefOid";
    let oids = sys.run(&[
        "gh", "pr", "view", req.n, "-R", req.repo, "--json", fields, "-q", q,
    ]);
    let mut two = oids.out.split_whitespace();
    match (oids.ok(), two.next(), two.next()) {
        (true, Some(base), Some(head)) => Ok((base.to_string(), head.to_string())),
        _ => {
            let err = crate::sms::read::last_line(&oids.err);
            let checkout = req.checkout;
            Err(format!(
                ", and gh pr view gave no base and head to read it from {checkout}: {err}"
            ))
        }
    }
}

/// The paths of PR N from CHECKOUT's git, or the end of the sentence that says why not.
fn from_git(sys: &Sys, req: Req) -> Result<Vec<String>, String> {
    let Req {
        with,
        checkout,
        remote,
        ..
    } = req;
    if checkout.is_empty() {
        return Err(" and no checkout was given to read it from".into());
    }
    let (base, head) = base_head(sys, req)?;
    let (base, head) = (base.as_str(), head.as_str());
    let got = fetch::fetch(sys, checkout, 0, &[remote, base, head]);
    if !got.ok() {
        let cause = got.out.trim_end_matches('\n');
        return Err(format!(", and git fetch in {checkout} failed: {cause}"));
    }
    // A success keeps its stderr to itself: a huge diff warns about skipped rename detection.
    // --numstat --no-renames lists a rename as its two paths, each counted.
    let stat: &[&str] = if with {
        &["--numstat", "--no-renames"]
    } else {
        &["--name-status", "-M"]
    };
    let range = format!("{base}...{head}");
    // Unquoted, or a path that is not ASCII matches no rule.
    let mut args = vec!["-c", "core.quotePath=false", "diff"];
    args.extend_from_slice(stat);
    args.push(&range);
    let diff = sys.git(checkout, &args);
    if !diff.ok() {
        let err = crate::sms::read::last_line(&diff.err);
        return Err(format!(
            ", and git diff {range} in {checkout} failed: {err}"
        ));
    }
    Ok(diff
        .out
        .lines()
        .filter(|l| !l.is_empty())
        .flat_map(|l| diff_line(l, with))
        .collect())
}

/// One line of `git diff --numstat` (WITH) or `--name-status` as the paths it names.
fn diff_line(l: &str, with: bool) -> Vec<String> {
    let f: Vec<&str> = l.split('\t').collect();
    if with {
        let count = match (f[0], f.get(1)) {
            ("-", _) => "-".to_string(),
            (a, d) => (num(a) + num(d.copied().unwrap_or(""))).to_string(),
        };
        return vec![format!("{count}\t{}", f.get(2).copied().unwrap_or(""))];
    }
    let mut out = vec![f[f.len() - 1].to_string()];
    if f[0].starts_with('R') && f.len() > 1 {
        out.push(f[1].to_string());
    }
    out
}

/// awk's number of a field: its leading digits, 0 for none.
fn num(s: &str) -> u64 {
    s.bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0, |n, b| n * 10 + u64::from(b - b'0'))
}
