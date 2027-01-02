//! dotfiles-deploy's entry and report: the text report with its legend and diffs, --json, and the
//! --apply flow that repairs, re-checks and says whether it converged.

use super::classify::State;
use super::same_content;
use crate::fs_path::present;
use agent_core::paths::tilde;
use std::path::{Path, PathBuf};

const HELP: &str = include_str!("help/dotfiles-deploy.txt");

/// How many lines of each copy's diff the report shows.
const DIFF_CAP: usize = 40; // limit(size): a screenful of diff per copy

const LEGEND: &str = "
  MIRROR  -> a physical copy is serving this path. `dotfiles-deploy --apply` replaces the
             copy with a link to the tracked source (backing it up first if it differs).
  MISSING -> stow has not attached it. --apply links it; `stow --no-folding .` also works.
  ABSLINK -> --apply rewrites the absolute link as the relative one stow writes, so
             `stow --no-folding .` stops aborting on it.
  FOLDED  -> --apply unfolds it: a link per file, runtime entries moved out of the checkout
             into $HOME (a CACHEDIR.TAG build cache stays). A tracked path stow ignores stays
             linked; --drop <path> leaves it out. An untracked file git does not ignore
             blocks it; commit, ignore or move that file. Close an app whose state lives
             there first, or use --only.
  STALE   -> --apply (and --missing) removes the dangling link, once its checkout is settled.
  MISLINKED -> a link row's path (.stow-local-links) links elsewhere; --apply (and --missing)
             points it at the row's source; a shared ~/.claude entry re-shares the account homes.
  RUNTIME -> --apply moves the directory out of the checkout to where its link stood.
  UNBUILT -> `dotfiles-autopull --now ~/.dotfiles` builds it; a build that fails is reported in
             ~/.cache/dotfiles-autopull/autopull.log. --apply builds nothing. One no crate
             builds is a dead tracked link: fix or delete it in the repo.

  A path listed here that SHOULD NOT deploy at all belongs in the owning repo's
  .stow-local-ignore. Do not add a skip list to this script - a second place that decides
  what deploys is how the first one stopped being true.
";

#[derive(PartialEq)]
enum Format {
    Text,
    Quiet,
    Json,
}

/// The parsed command line.
struct Args {
    apply: bool,
    format: Format,
    only_missing: bool,
    only: Vec<String>,
    drops: Vec<String>,
}

/// Parses the flags; Err is the exit code (help printed, or a usage error said).
fn parse(args: &[String]) -> Result<Args, i32> {
    let mut a = Args {
        apply: false,
        format: Format::Text,
        only_missing: false,
        only: Vec::new(),
        drops: Vec::new(),
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--check" => a.apply = false,
            "--apply" => a.apply = true,
            "--quiet" => a.format = Format::Quiet,
            "--json" => a.format = Format::Json,
            "--missing" => a.only_missing = true,
            "--only" => {
                a.only.push(home_path("--only", args.get(i + 1))?);
                i += 1;
            }
            "--drop" => {
                a.drops.push(home_path("--drop", args.get(i + 1))?);
                i += 1;
            }
            "-h" | "--help" => return Err(super::print_help(HELP)),
            x => {
                eprintln!("dotfiles-deploy: unknown argument: {x} (try --help)");
                return Err(2);
            }
        }
        i += 1;
    }
    if !a.drops.is_empty() && !a.apply {
        eprintln!("dotfiles-deploy: --drop goes with --apply, whose unfold it changes");
        return Err(2);
    }
    Ok(a)
}

/// The path `flag` names, relative to $HOME; Err is the exit code of the usage error it said.
fn home_path(flag: &str, word: Option<&String>) -> Result<String, i32> {
    let Some(p) = word else {
        eprintln!("dotfiles-deploy: {flag} needs a path");
        return Err(2);
    };
    if p.starts_with('/') || p == "." || p == "./" || p == ".." || p.starts_with("../") {
        eprintln!("dotfiles-deploy: {flag} takes a path under ~, relative: {p}");
        return Err(2);
    }
    Ok(p.strip_suffix('/').unwrap_or(p).to_string())
}

/// dotfiles-deploy: exit 0 clean (or converged), 1 work to do (or did not converge), 2 refused.
pub fn cli(args: &[String]) -> i32 {
    // The two rules bash callers share with the repair, as verbs: before the work-machine refusal,
    // since theme-switch links on a work Mac too.
    match args.first().map(String::as_str) {
        Some("link") => return link_verb(&args[1..]),
        Some("stop-gone") => {
            for p in &args[1..] {
                super::repair::stop_gone_unit(p, "");
            }
            return 0;
        }
        _ => {}
    }
    let a = match parse(args) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    if let Some(rc) = super::refuse_work("dotfiles-deploy") {
        return rc;
    }
    let mut s = match State::build(a.only_missing, a.only, a.apply) {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    s.drops = a.drops.into_iter().map(|d| (d, false)).collect();
    s.classify();
    if a.format == Format::Text {
        for h in &s.held {
            eprintln!("{h}");
        }
    }
    if a.apply {
        return apply(&mut s);
    }
    match a.format {
        Format::Quiet => {}
        Format::Json => print!("{}", json(&s)),
        Format::Text => print!("{}", text(&s)),
    }
    i32::from(!s.findings.is_empty())
}

/// `link <link> <src>`: replace <link> with the relative link stow writes to <src> (stow::link);
/// 1 with a line when the text cannot be worked out or the link not written, 2 on a usage error.
fn link_verb(args: &[String]) -> i32 {
    let [link, src] = args else {
        eprintln!("dotfiles-deploy: usage: dotfiles-deploy link <link> <source>");
        return 2;
    };
    if super::stow::link(link, src) {
        return 0;
    }
    eprintln!("dotfiles-deploy: could not link {link} to {src}");
    1
}

/// --apply: repair every finding, then re-check; 0 when it converged.
fn apply(s: &mut State) -> i32 {
    let n = s.manifest.len();
    if s.findings.is_empty() {
        if s.only_missing {
            println!("dotfiles-deploy: nothing to attach - none of {n} deploy path(s) is missing");
        } else {
            println!("dotfiles-deploy: nothing to do - all {n} deploy path(s) already resolve to their tracked source");
        }
        return i32::from(unused_drops(s) > 0);
    }
    println!("dotfiles-deploy: repairing {} path(s)", s.findings.len());
    print!("{}", diffs(s));
    println!();
    if let Some(old) = s.apply_all() {
        s.failed += reshare(&s.pub_dir);
        wake(&old);
    }
    s.failed += unused_drops(s);
    s.classify();
    if s.findings.is_empty() && s.failed == 0 {
        if s.only_missing {
            println!("\ndotfiles-deploy: converged - {} path(s) linked or pruned, none missing now (copies not checked: --missing)", s.applied);
        } else {
            println!(
                "\ndotfiles-deploy: converged - {} path(s) repaired, re-check is clean",
                s.applied
            );
        }
        return 0;
    }
    eprintln!(
        "\ndotfiles-deploy: DID NOT CONVERGE - {} repaired, {} refused, {} still wrong",
        s.applied,
        s.failed,
        s.findings.len()
    );
    eprint!("{}", text(s));
    1
}

/// How many --drop paths did not leave $HOME: a typo, or a link no unfold of this run made.
fn unused_drops(s: &State) -> usize {
    let left = |d: &str| !present(format!("{}/{d}", s.home)) && s.tracked_anywhere(d);
    let unused: Vec<_> = s
        .drops
        .iter()
        .filter(|(d, used)| !used && !left(d))
        .collect();
    for (d, _) in &unused {
        eprintln!("  FAIL  --drop {d} - not a tracked path stow ignores under a directory unfolded now; a link an earlier unfold kept is removed by hand");
    }
    unused.len()
}

/// Every account home links one hop to the file `~/.claude/<entry>` resolved to when it was
/// shared, so a repair that moved one re-shares them in the same pass (`claude-acct link`'s
/// share step), or their sessions run on the old file: the fleet settings without its guards.
fn reshare(pub_dir: &str) -> usize {
    let c = crate::acct::accounts::Ctx::new(&Path::new(pub_dir).join(".local"));
    match crate::acct::link::share_all(&c) {
        0 => {
            println!("  shared    ~/.claude again with every account home (claude-acct link)");
            0
        }
        n => {
            eprintln!("  FAIL  {n} account home entr(ies) not re-shared with ~/.claude (claude-acct link)");
            n
        }
    }
}

/// After the links moved (main's and every account home's), each file they resolved to before is
/// rewritten with its own bytes, so a running session that watches it re-reads its settings
/// through the moved link (`acct::link::wake_watchers`, ar-12459). Never a failure: the links are
/// right either way, and a session that stays on the old file is fixed by its next start.
fn wake(old: &[PathBuf]) {
    for f in old {
        if crate::acct::link::wake_watchers(f) {
            println!("  woke      the sessions watching {}", f.display());
        }
    }
}

/// The diff of each MIRROR copy whose content differs, DIFF_CAP lines each.
fn diffs(s: &State) -> String {
    let mut out = String::new();
    for f in s.findings.iter().filter(|f| f.status == "MIRROR") {
        let src = format!("{}/{}", s.dir_of(&f.owner), f.path);
        if same_content(&src, &f.phys) || Path::new(&f.phys).is_dir() {
            continue;
        }
        if out.is_empty() {
            out.push_str("\n  --- what is running vs what is tracked ---\n");
        }
        out.push('\n');
        let mut cmd = std::process::Command::new("diff");
        cmd.args([
            "-u",
            "--label",
            &format!("tracked   {}/{}", f.owner, f.path),
            "--label",
            &format!("deployed  {}", tilde(Path::new(&f.phys))),
            "--",
            &src,
            &f.phys,
        ])
        .stderr(std::process::Stdio::null());
        let body = fleet_base::output(&mut cmd)
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        for l in body.lines().take(DIFF_CAP) {
            out.push_str(&format!("  {l}\n"));
        }
        out.push_str(&format!("  (diff capped at {DIFF_CAP} lines)\n"));
    }
    out
}

/// The text report.
pub fn text(s: &State) -> String {
    let mut out = String::new();
    for (name, dir) in &s.skipped {
        out.push_str(&format!(
            "dotfiles-deploy: NOT CHECKED - {name} repo at {dir} is absent or not a git repo\n"
        ));
    }
    let m = s.manifest.len();
    if s.findings.is_empty() {
        if s.only_missing {
            out.push_str(&format!("dotfiles-deploy: clean - none of {m} deploy path(s) is missing (copies not checked: --missing)\n"));
        } else {
            out.push_str(&format!(
                "dotfiles-deploy: clean - all {m} deploy path(s) resolve to their tracked source\n"
            ));
        }
        return out;
    }
    out.push_str(&format!(
        "dotfiles-deploy: {} of {m} deploy path(s) do NOT resolve to their tracked source\n\n",
        s.findings.len()
    ));
    for f in &s.findings {
        out.push_str(&format!(
            "  {:<7} {:<8} {:<52} {}\n",
            f.status, f.owner, f.path, f.detail
        ));
    }
    out.push_str(&diffs(s));
    out.push_str(LEGEND);
    out
}

/// The --json report: `{"deploy_paths":N,"findings":[...]}`.
pub fn json(s: &State) -> String {
    use fleet_base::json::quote;
    let rows: Vec<String> = s
        .findings
        .iter()
        .map(|f| {
            format!(
                "{{\"status\":{},\"repo\":{},\"path\":{},\"deployed_from\":{},\"detail\":{}}}",
                quote(f.status),
                quote(&f.owner),
                quote(&f.path),
                quote(&f.phys),
                quote(&f.detail)
            )
        })
        .collect();
    format!(
        "{{\"deploy_paths\":{},\"findings\":[{}]}}\n",
        s.manifest.len(),
        rows.join(",")
    )
}
