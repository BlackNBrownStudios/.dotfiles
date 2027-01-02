//! dotfiles-drift: is what is merged what is running? BEHIND (a checkout behind origin/main),
//! MIRROR (a private file copied into the public tree), LINK (a tracked file $HOME does not serve
//! from the repo) and HELPER (a git config that names a credential helper that is gone).
use agent_core::forge::remote::git as git_text;

use super::{git, home, is_repo_root, priv_repo, pub_repo};
use crate::fs_path::is_link;
use fleet_base::ere::Ere;
use std::path::Path;

const HELP: &str = include_str!("help/dotfiles-drift.txt");

const LEGEND: &str = "
  BEHIND -> check the tree out on origin/main (or merge it into your branch)
  MIRROR -> do NOT refresh the copy. Copying fixes it today and re-arms it for the
            next private commit - that loop is why this drift kept coming back.
            Replace the duplicate with a link to the repo that OWNS the file, so
            there is one source of truth and it cannot disagree with itself:
              dotfiles-deploy --apply   (writes the relative link stow owns; an
              absolute one aborts `stow .`)
  LINK   -> run `dotfiles-deploy --apply`, then re-check.
            Preview with `dotfiles-deploy --check` first. It deploys tracked files,
            attaches missing links, and rewrites absolute links into the relative
            form stow owns; an absolute link can abort the whole `stow .` run.
            A copy: review the diff and commit any live value worth keeping before
            applying. Differing copies are backed up before replacement.
  HELPER -> point that config at a helper that exists. On a fleet worker the
            private clone's is written by home-config's fleet-worker play: fix
            the role and re-run the play, or the next run writes it back.
";

struct Finding {
    kind: &'static str,
    repo: String,
    path: String,
    detail: String,
}

/// dotfiles-drift [--quiet|--json]: exit 0 when merged == deployed, 1 on any finding.
pub fn cli(args: &[String]) -> i32 {
    let mode = args.first().map_or("", String::as_str);
    if mode == "-h" || mode == "--help" {
        return super::print_help(HELP);
    }
    let (pubr, privr) = (pub_repo(), priv_repo());
    let grace = behind_grace();
    let mut f = Vec::new();
    check_behind(&mut f, &pubr, "public", grace);
    check_behind(&mut f, &privr, "private", grace);
    check_mirror(&mut f, &pubr, &privr);
    check_links(&mut f, &pubr, "public");
    check_links(&mut f, &privr, "private");
    check_helpers(&mut f, &pubr, "public");
    check_helpers(&mut f, &privr, "private");
    let n = f.len();
    match mode {
        "--quiet" => return i32::from(n > 0),
        "--json" => {
            use fleet_base::json::quote;
            let rows: Vec<String> = f
                .iter()
                .map(|x| {
                    format!(
                        "{{\"type\":{},\"repo\":{},\"path\":{},\"detail\":{}}}",
                        quote(x.kind),
                        quote(&x.repo),
                        quote(&x.path),
                        quote(&x.detail)
                    )
                })
                .collect();
            println!("{{\"drift\":{n},\"findings\":[{}]}}", rows.join(","));
            return i32::from(n > 0);
        }
        _ => {}
    }
    if n == 0 {
        println!("dotfiles-drift: clean - merged == deployed");
        return 0;
    }
    print!("dotfiles-drift: {n} finding(s) - merged is NOT deployed\n\n");
    for x in &f {
        println!("  {:<7} {:<8} {:<46} {}", x.kind, x.repo, x.path, x.detail);
    }
    print!("{LEGEND}");
    1
}

/// How far back origin/main may be and still not count as BEHIND: dotfiles-autopull's flight
/// window (`--flight-secs`), so a merge autopull has not had a pass to pull is not reported.
fn behind_grace() -> u64 {
    let Ok(local) = fleet_base::checkout::local() else {
        return 0;
    };
    let mut cmd = std::process::Command::new(local.join("bin/dotfiles-autopull"));
    cmd.arg("--flight-secs")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let (_, out) = fleet_base::code_and_out(&mut cmd);
    let t = out.trim_end_matches('\n');
    if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
        t.parse().unwrap_or(0)
    } else {
        0
    }
}

fn check_behind(f: &mut Vec<Finding>, repo: &str, name: &str, grace: u64) {
    if !is_repo_root(repo) {
        return;
    }
    let Some(head) = git_text(repo, &["rev-parse", "--abbrev-ref", "HEAD"]) else {
        return;
    };
    let mut base = "origin/main".to_string();
    let aged = format!("origin/main@{{{grace}.seconds.ago}}");
    if grace > 0 && git(repo, &["rev-parse", "--quiet", "--verify", &aged]).is_some() {
        base = aged;
    }
    let n: u64 = git_text(repo, &["rev-list", "--count", &format!("HEAD..{base}")])
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0);
    if n > 0 {
        f.push(Finding {
            kind: "BEHIND",
            repo: name.into(),
            path: head,
            detail: format!("{n} commit(s) on origin/main not in the checked-out tree"),
        });
    }
}

/// The paths origin/main tracks in `repo` that match `re`.
fn tracked_on_main(repo: &str, re: &str) -> Vec<String> {
    let re = Ere::new(re);
    git_text(repo, &["ls-tree", "-r", "--name-only", "origin/main"])
        .unwrap_or_default()
        .lines()
        .filter(|p| !p.is_empty() && re.is_match(p))
        .map(str::to_string)
        .collect()
}

fn check_mirror(f: &mut Vec<Finding>, pubr: &str, privr: &str) {
    if !is_repo_root(privr) {
        return;
    }
    for p in tracked_on_main(
        privr,
        r"^\.(local/bin|local/lib|config/systemd/user)/[^/]+$",
    ) {
        let pub_file = format!("{pubr}/{p}");
        if !Path::new(&pub_file).is_file() || is_link(&pub_file) {
            continue;
        }
        let tree = git_text(privr, &["ls-tree", "origin/main", "--", &p]).unwrap_or_default();
        if tree.split_whitespace().next() == Some("120000") {
            continue;
        }
        let same = match (
            git(privr, &["show", &format!("origin/main:{p}")]),
            std::fs::read(&pub_file),
        ) {
            (Some(a), Ok(b)) => a == b,
            _ => false,
        };
        let detail = if same {
            "duplicate copy, matches for now - drifts on the next private commit"
        } else {
            "deployed copy differs from tracked source"
        };
        f.push(Finding {
            kind: "MIRROR",
            repo: "private".into(),
            path: p,
            detail: detail.into(),
        });
    }
}

fn check_links(f: &mut Vec<Finding>, repo: &str, name: &str) {
    if !is_repo_root(repo) {
        return;
    }
    let h = home();
    // A link row (.stow-local-links) serves its path from another tracked file: ~/.claude/settings.json
    // is .claude/fleet/settings.json.
    let rows = std::fs::read_to_string(format!("{repo}/.stow-local-links")).unwrap_or_default();
    let rows = super::classify::link_rows(&rows);
    let bins = tracked_on_main(repo, r"^\.local/(bin|lib)/[^/]+$");
    for (p, src) in bins.into_iter().map(|p| (p.clone(), p)).chain(rows) {
        if is_link(format!("{repo}/{src}")) {
            continue;
        }
        let target = format!("{h}/{p}");
        let detail = if !Path::new(&target).exists() {
            if is_link(&target) {
                "symlink dangles (target missing)"
            } else {
                "not linked into $HOME (stow has not run)"
            }
        } else if !fleet_base::same_file(&target, format!("{repo}/{src}")) {
            "served by a copy, so merges to it do not deploy"
        } else {
            continue;
        };
        f.push(Finding {
            kind: "LINK",
            repo: name.into(),
            path: p,
            detail: detail.into(),
        });
    }
}

fn check_helpers(f: &mut Vec<Finding>, repo: &str, name: &str) {
    if !is_repo_root(repo) {
        return;
    }
    for g in super::cred_helper::gone(repo) {
        let detail = format!("{} names {}, which is not there", g.key, g.program);
        // Both repos read the user's own config, so a fault there is found twice.
        if f.iter().any(|x| x.path == g.file && x.detail == detail) {
            continue;
        }
        f.push(Finding {
            kind: "HELPER",
            repo: name.into(),
            path: g.file,
            detail,
        });
    }
}
