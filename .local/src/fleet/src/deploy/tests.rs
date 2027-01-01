//! The stow-ignore matcher, the link texts stow writes, and the crate-link test. Every ignore rule
//! here was re-derived against GNU Stow 2.4.1 (`stow -v3 --simulate` over a fixture package): get
//! one slightly too wide and a mirror goes unrepaired, too narrow and a README is demanded in $HOME.
//! README.md, .gitignore and .stow-local-ignore are tracked in both repos and are only not a
//! dual-ownership conflict because both lists ignore all three.

use super::ignore::Ignore;
use super::skills::relative_to;
use super::stow::{bin_crate, crate_borrow, crate_links, crate_target, link_text_for};
use std::path::Path;

fn ign(pats: &[&str]) -> Ignore {
    Ignore::from_patterns(&pats.iter().map(|s| s.to_string()).collect::<Vec<_>>())
}

/// The rules of an ignore file holding these lines, read as a repo's list is.
fn ign_file(tag: &str, lines: &[&str]) -> Ignore {
    let d = std::env::temp_dir().join(format!("deploy-ign-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join(".stow-local-ignore"), lines.join("\n") + "\n").unwrap();
    let i = Ignore::load(&d.to_string_lossy());
    std::fs::remove_dir_all(&d).unwrap();
    i
}

#[test]
fn an_anchored_top_level_pattern_excludes_only_the_top_level_file() {
    let mut i = ign(&[r"^/README\.md$"]);
    assert!(i.ignored("README.md"));
    assert!(!i.ignored(".local/bin/README.md"));
    assert!(!i.ignored("sub/README.md"));
}

#[test]
fn a_slashless_pattern_matches_the_basename_at_any_depth() {
    let mut i = ign(&["hypr"]);
    assert!(i.ignored(".config/hypr"));
    assert!(i.ignored(".local/bin/hypr"));
    assert!(i.ignored("hypr"));
}

#[test]
fn patterns_are_anchored_so_a_substring_is_not_a_match() {
    let mut i = ign(&["hypr", "notes"]);
    assert!(!i.ignored(".local/bin/xhyprx"));
    assert!(!i.ignored(".local/bin/notes.txt"));
    assert!(!i.ignored(".local/bin/notes-sync"));
    let mut g = ign(&[r"^/\.git$"]);
    assert!(g.ignored(".git"));
    assert!(!g.ignored(".gitignore"));
    assert!(!g.ignored(".gitmodules"));
}

#[test]
fn ignoring_a_directory_ignores_everything_under_it() {
    let mut i = ign(&[r"^/\.config/hypr$"]);
    assert!(i.ignored(".config/hypr"));
    assert!(i.ignored(".config/hypr/hyprland.conf"));
    assert!(i.ignored(".config/hypr/scripts/deep/thing.sh"));
    assert!(!i.ignored(".config/hyprpaper.conf"));
    assert!(!i.ignored(".local/hypr/x.conf"));
}

#[test]
fn only_the_top_level_stow_local_ignore_is_always_ignored() {
    let mut i = ign(&[r"^/\.git$"]);
    assert!(i.ignored(".stow-local-ignore"));
    assert!(!i.ignored("deep/nest/.stow-local-ignore"));
}

#[test]
fn comments_blanks_and_uncompilable_patterns_match_nothing() {
    let mut i = ign_file(
        "comments",
        &["# a comment", "", "   ", r"^/README\.md$", "bad(", "hypr"],
    );
    assert!(i.ignored("README.md"));
    assert!(i.ignored(".config/hypr"));
    assert!(!i.ignored("# a comment"));
    assert!(!i.ignored("bad("));
    assert!(!i.ignored("anything.txt"));
}

#[test]
fn surrounding_whitespace_is_trimmed_off_a_pattern() {
    assert!(ign_file("trim", &[r"  ^/README\.md$  "]).ignored("README.md"));
}

#[test]
fn a_repo_with_no_ignore_file_gets_stows_defaults() {
    let mut i = Ignore::load("/nonexistent/no-such-repo");
    assert!(i.ignored(".git"));
    assert!(i.ignored("README.md"));
    assert!(i.ignored("notes.txt~"));
    assert!(!i.ignored(".local/bin/tool"));
}

#[test]
fn the_three_paths_both_repos_track_are_ignored_by_both() {
    let public = [
        r"^/\.git$",
        r"^/\.gitignore$",
        r"^/\.gitmodules$",
        r"^/\.github$",
        r"^/AGENTS\.md$",
        r"^/README\.md$",
    ];
    let private = [
        r"^/\.git$",
        r"^/\.gitignore$",
        r"^/\.stow-local-ignore$",
        r"^/README\.md$",
    ];
    for list in [&public[..], &private[..]] {
        let mut i = ign(list);
        for p in ["README.md", ".gitignore", ".stow-local-ignore"] {
            assert!(i.ignored(p), "{p} would deploy and be dual-owned");
        }
    }
}

#[test]
fn the_public_list_does_not_swallow_a_real_deploy_path() {
    let mut i = ign(&[
        r"^/\.git$",
        r"^/\.gitignore$",
        r"^/\.github$",
        r"^/AGENTS\.md$",
        r"^/README\.md$",
        r"^/\.local/src/installation_scripts$",
        "^/etc$",
        r"^/\.config/karabiner$",
        r"^/\.config/aerospace$",
    ]);
    for p in [
        ".local/bin/dotfiles-deploy",
        ".local/bin/dotfiles-drift",
        ".local/lib/lab-feed.sh",
        ".config/shared-hooks/lab-roots.sh",
        ".local/src/tmux/editor.sh",
    ] {
        assert!(!i.ignored(p), "the public list wrongly excludes {p}");
    }
    assert!(i.ignored(".local/src/installation_scripts/install_arch.sh"));
    assert!(i.ignored(".config/karabiner/karabiner.json"));
}

#[test]
fn stow_writes_the_link_up_to_the_common_prefix_then_down() {
    let d = std::env::temp_dir().join(format!("deploy-link-{}", std::process::id()));
    let (home, repo) = (d.join("home"), d.join("home/.dotfiles"));
    std::fs::create_dir_all(home.join(".config/x")).unwrap();
    std::fs::create_dir_all(repo.join(".config/x")).unwrap();
    let h = home.to_string_lossy();
    let r = repo.to_string_lossy();
    assert_eq!(
        link_text_for(
            &format!("{h}/.config/x/a.conf"),
            &format!("{r}/.config/x/a.conf")
        )
        .as_deref(),
        Some("../../.dotfiles/.config/x/a.conf")
    );
    assert_eq!(
        link_text_for(&format!("{h}/.zshrc"), &format!("{r}/.zshrc")).as_deref(),
        Some(".dotfiles/.zshrc")
    );
    assert_eq!(
        link_text_for(&format!("{h}/no/such/f"), &format!("{r}/f")),
        None
    );
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_crate_link_is_one_level_up_into_a_release_dir() {
    assert!(crate_target("../src/target/release/day-log"));
    assert!(crate_target("../src/timebox/target/release/timebox"));
    assert!(!crate_target("../../src/target/release/day-log"));
    assert!(!crate_target("/abs/target/release/day-log"));
    assert!(!crate_target("../lib/plain.sh"));
}

#[test]
fn relative_to_walks_up_then_down() {
    assert_eq!(
        relative_to(Path::new("/a/b/c"), Path::new("/a/d/e")),
        "../../d/e"
    );
    assert_eq!(relative_to(Path::new("/a/b"), Path::new("/a/b")), ".");
    assert_eq!(relative_to(Path::new("/a"), Path::new("/a/b/c")), "b/c");
}

#[test]
fn the_live_public_list_leaves_the_desktop_configs_to_deploy() {
    // A listed dir gets no link for a new file under it: hypr/shaders went undeployed that way.
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
    let mut i = Ignore::load(root);
    assert!(
        i.ignored(".config/karabiner"),
        "not the repo's own list: {root}"
    );
    for dir in ["hypr", "waybar", "wofi", "kitty"] {
        for p in [format!(".config/{dir}"), format!(".config/{dir}/new.conf")] {
            assert!(
                !i.ignored(&p),
                ".stow-local-ignore keeps {p} from deploying"
            );
        }
    }
}

/// A checkout at `dir` with one crate link, `.local/bin/tool -> ../src/target/release/tool`.
fn crate_checkout(dir: &Path) -> std::path::PathBuf {
    std::fs::create_dir_all(dir.join(".local/bin")).unwrap();
    std::os::unix::fs::symlink("../src/target/release/tool", dir.join(".local/bin/tool")).unwrap();
    dir.join(".local/src/target/release/tool")
}

/// A front stub at `p` that prints `name` and exits `rc` on `--version`.
fn build(p: &Path, name: &str, rc: i32) {
    agent_core::exec_stub::write_exec(
        p,
        &format!("#!/bin/sh\n[ \"$1\" = --version ] && exit {rc}\necho {name}\n"),
    );
}

#[test]
fn crate_borrow_keeps_a_build_that_runs_and_replaces_one_that_does_not() {
    let s = fleet_base::test_util::Scratch::new("crate-borrow");
    let (main, tree) = (s.0.join("main"), s.0.join("tree"));
    let main_bin = crate_checkout(&main);
    let tree_bin = crate_checkout(&tree);
    assert_eq!(
        crate_links(&tree),
        vec![("tool".to_string(), tree_bin.clone())]
    );
    // NEGATIVE CONTROL: no build in the main checkout to copy fails the call.
    assert!(!crate_borrow(&main, &tree));
    build(&main_bin, "main-build", 0);
    assert!(crate_borrow(&main, &tree), "a missing build is copied");
    assert!(!tree_bin.is_symlink(), "a copy, never a link");
    assert!(std::fs::read_to_string(&tree_bin)
        .unwrap()
        .contains("main-build"));
    build(&tree_bin, "own-build", 0);
    assert!(crate_borrow(&main, &tree));
    assert!(
        std::fs::read_to_string(&tree_bin)
            .unwrap()
            .contains("own-build"),
        "a build that runs is kept"
    );
    build(&tree_bin, "stale-build", 3);
    assert!(crate_borrow(&main, &tree));
    assert!(
        std::fs::read_to_string(&tree_bin)
            .unwrap()
            .contains("main-build"),
        "a refused build is replaced"
    );
    // NEGATIVE CONTROL: a main build that does not fit the tree either is copied and fails the call.
    build(&main_bin, "skewed-build", 3);
    build(&tree_bin, "stale-build", 3);
    assert!(!crate_borrow(&main, &tree));
    assert!(std::fs::read_to_string(&tree_bin)
        .unwrap()
        .contains("skewed-build"));
}

/// A front stub at `p` that prints `name`, and `line` on `--version` with exit 0.
fn build_line(p: &Path, name: &str, line: &str) {
    agent_core::exec_stub::write_exec(
        p,
        &format!(
            "#!/bin/sh\n[ \"$1\" = --version ] && {{ echo '{line}'; exit 0; }}\necho {name}\n"
        ),
    );
}

#[test]
fn crate_borrow_replaces_a_build_that_checks_no_bash_unless_it_is_froms() {
    // An all-Rust front exits 0 on --version however old it is: a tree kept a fleet-shepherd from
    // before .githooks/post-checkout linked to it, and every checkout there failed (ar-11282).
    let s = fleet_base::test_util::Scratch::new("crate-borrow-none");
    let (main, tree) = (s.0.join("main"), s.0.join("tree"));
    let main_bin = crate_checkout(&main);
    let tree_bin = crate_checkout(&tree);
    let holds = |name: &str| std::fs::read_to_string(&tree_bin).unwrap().contains(name);
    build_line(&tree_bin, "old-build", "tool 0.1.0 src old bash none");
    // NEGATIVE CONTROL: with no build in main the tree's own is kept, and the call passes.
    assert!(crate_borrow(&main, &tree));
    assert!(holds("old-build"));
    build_line(&main_bin, "main-build", "tool 0.1.0 src new bash none");
    assert!(crate_borrow(&main, &tree));
    assert!(
        holds("main-build"),
        "a bash-none build that is not main's is replaced"
    );
    build_line(&tree_bin, "same-build", "tool 0.1.0 src new bash none");
    assert!(crate_borrow(&main, &tree));
    assert!(holds("same-build"), "main's own build is kept");
    build_line(&tree_bin, "bash-build", "tool 0.1.0 src old bash abc123");
    assert!(crate_borrow(&main, &tree));
    assert!(
        holds("bash-build"),
        "a build whose exit 0 checked its bash is kept"
    );
    build_line(&tree_bin, "old-build", "tool 0.1.0 src old bash none");
    build(&main_bin, "broken-build", 3);
    assert!(crate_borrow(&main, &tree));
    assert!(
        holds("old-build"),
        "a main build that refuses never replaces one that runs"
    );
}

#[test]
fn the_link_verb_writes_stows_relative_link_over_a_stale_file_and_refuses_a_dir() {
    let d = std::env::temp_dir().join(format!("deploy-link-verb-{}", std::process::id()));
    let (home, repo) = (
        d.join("h/.config/kitty"),
        d.join("h/.dotfiles/.config/kitty"),
    );
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("theme.conf"), "x").unwrap();
    std::fs::write(home.join("theme.conf"), "stale render").unwrap();
    std::fs::create_dir_all(home.join("dir")).unwrap();
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let cli = |a: &[String]| super::report::cli(a);
    assert_eq!(
        cli(&["link".into(), s(&home)]),
        2,
        "one path is a usage error"
    );
    let (link, src) = (s(&home.join("theme.conf")), s(&repo.join("theme.conf")));
    assert_eq!(cli(&["link".into(), link.clone(), src]), 0);
    assert_eq!(
        std::fs::read_link(&link).unwrap(),
        Path::new("../../.dotfiles/.config/kitty/theme.conf")
    );
    let dir = s(&home.join("dir"));
    assert_eq!(cli(&["link".into(), dir.clone(), s(&repo)]), 1);
    assert!(Path::new(&dir).is_dir() && !Path::new(&dir).is_symlink());
    std::fs::remove_dir_all(&d).unwrap();
}

/// Runs `<fn> <args>` in bash with `.local/lib/<lib>` sourced: (succeeded, stdout).
fn bash_rule(lib: &str, f: &str, args: &[&str]) -> (bool, String) {
    let lib = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../lib")
        .join(lib);
    let mut cmd = std::process::Command::new("bash");
    cmd.arg("-c")
        .arg(r#". "$0" && "$@""#)
        .arg(&lib)
        .arg(f)
        .args(args);
    let out = fleet_base::output(&mut cmd).unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    (
        out.status.success(),
        text.trim_end_matches('\n').to_string(),
    )
}

/// The crate links of the parity fixture: each shape crate_target, is_crate_link and crate_link_builds tell apart.
const PARITY_LINKS: [(&str, &str); 6] = [
    ("agent-queue", "../src/target/release/agent-queue"),
    ("hub", "../src/target/release/hub"),
    ("old", "../rust/target/release/old"),
    ("gone", "../nowhere/target/release/gone"),
    ("script", "../src/tmux/tags.sh"),
    ("out", "../../elsewhere/target/release/q"),
];

/// The parity fixture under `d`: a checkout `co` whose workspace has a member with a [[bin]] and one
/// without, a crate outside it, and the links of PARITY_LINKS (plus one nested) in .local/bin.
fn parity_checkout(d: &Path) -> String {
    let co = d.join("co");
    let w = |p: &str, text: &str| {
        let p = co.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    w(
        ".local/src/Cargo.toml",
        "[workspace]\nmembers = [\n    \"fleet\",\n    \"hub-tui\",\n]\n",
    );
    w(
        ".local/src/fleet/Cargo.toml",
        "[package]\nname = \"fleet\"\n\n[[bin]]\nname = \"agent-queue\"\n",
    );
    w(
        ".local/src/hub-tui/Cargo.toml",
        "[package]\nname = \"hub\"\n",
    );
    w(".local/rust/Cargo.toml", "[package]\nname = \"old\"\n");
    let bin = co.join(".local/bin");
    std::fs::create_dir_all(bin.join("sub")).unwrap();
    for (name, t) in PARITY_LINKS {
        std::os::unix::fs::symlink(t, bin.join(name)).unwrap();
    }
    std::os::unix::fs::symlink("../../src/target/release/x", bin.join("sub/x")).unwrap();
    co.to_string_lossy().into_owned()
}

/// Parity: crate-links.sh is the bootstrap copy of stow.rs's crate rules (it runs before this front is
/// built, ar-11863), so each rule must answer as the Rust does over one fixture.
#[test]
fn the_bootstrap_crate_links_answer_as_stow_rs_does() {
    use super::stow::{crate_link_builds, is_crate_link};
    let d = std::env::temp_dir().join(format!("deploy-parity-crate-{}", std::process::id()));
    let c = parity_checkout(&d);
    let lib = "crate-links.sh";
    let texts = PARITY_LINKS.iter().map(|l| l.1);
    for t in texts.chain(["../src/target/debug/q", "/x/src/target/release/q"]) {
        assert_eq!(
            bash_rule(lib, "crate_target", &[t]).0,
            crate_target(t),
            "crate_target {t}"
        );
    }
    let paths = PARITY_LINKS.iter().map(|l| format!(".local/bin/{}", l.0));
    for p in paths.chain([
        ".local/bin/sub/x".into(),
        ".local/bin/none".into(),
        "README.md".into(),
    ]) {
        let is = is_crate_link(&c, &p);
        assert_eq!(
            bash_rule(lib, "is_crate_link", &[&c, &p]).0,
            is,
            "is_crate_link {p}"
        );
        if is {
            let builds = crate_link_builds(&c, &p);
            assert_eq!(
                bash_rule(lib, "crate_link_builds", &[&c, &p]).0,
                builds,
                "crate_link_builds {p}"
            );
        }
    }
    for b in ["agent-queue", "hub", "fleet", "none"] {
        let (ok, out) = bash_rule(lib, "bin_crate", &[&c, b]);
        assert_eq!(ok.then_some(out), bin_crate(&c, b), "bin_crate {b}");
    }
    std::fs::remove_dir_all(&d).unwrap();
}

/// Parity: crate-links.sh's crate_links and crate_links_at list what stow.rs's do, the links on disk
/// and the links a rev tracks once the checkout's own are gone.
#[test]
fn the_bootstrap_crate_link_lists_answer_as_stow_rs_does() {
    use super::stow::crate_links_at;
    let d = std::env::temp_dir().join(format!("deploy-parity-lists-{}", std::process::id()));
    let c = parity_checkout(&d);
    let lib = "crate-links.sh";
    let lines = |v: Vec<(String, std::path::PathBuf)>| {
        v.iter()
            .map(|(n, p)| format!("{n}\t{}", p.display()))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let on_disk = lines(crate_links(Path::new(&c)));
    assert_eq!(
        bash_rule(lib, "crate_links", &[&c]).1,
        on_disk,
        "crate_links"
    );
    assert!(on_disk.contains("agent-queue\t") && !on_disk.contains("script"));
    // At a rev: the same links committed, then the checkout's own removed, so only git can answer.
    let g = |args: &[&str]| {
        // no host hook or signing key reaches the fixture's commit
        let mut cmd = agent_core::forge::remote::git_cmd(
            &c,
            &[
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
            ],
        );
        cmd.args(args);
        assert!(
            fleet_base::output(&mut cmd).unwrap().status.success(),
            "git {args:?}"
        );
    };
    g(&["init", "-q"]);
    g(&["add", ".local"]);
    g(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "-qm",
        "x",
    ]);
    std::fs::remove_dir_all(Path::new(&c).join(".local/bin")).unwrap();
    assert!(crate_links(Path::new(&c)).is_empty());
    let at = lines(crate_links_at(Path::new(&c), "HEAD"));
    assert_eq!(at, on_disk, "crate_links_at HEAD");
    assert_eq!(
        bash_rule(lib, "crate_links_at", &[&c, "HEAD"]).1,
        at,
        "crate_links_at"
    );
    assert!(crate_links_at(Path::new(&c), "no-such-rev").is_empty());
    std::fs::remove_dir_all(&d).unwrap();
}

/// The members a workspace lists and the bins a manifest declares, as crate-links.sh reads them.
#[test]
fn members_and_bins_read_as_the_bash_reads_them() {
    use super::stow::{members, ws_member};
    let d = std::env::temp_dir().join(format!("deploy-members-{}", std::process::id()));
    let c = parity_checkout(&d);
    assert_eq!(members(&c), ["fleet", "hub-tui"]);
    assert!(ws_member(&c, "hub-tui") && !ws_member(&c, "rust"));
    // hub-tui's package is named hub but declares no [[bin]]: the package name is no bin
    assert_eq!(bin_crate(&c, "hub"), None);
    assert_eq!(
        bin_crate(&c, "agent-queue"),
        Some(".local/src/fleet".into())
    );
    std::fs::remove_dir_all(&d).unwrap();
}

/// Parity: stow-link.sh's stow_link_text is link_text_for:
/// a link beside its source, one under a folded (linked) parent, one into a sibling tree, one unresolvable.
#[test]
fn the_bootstrap_stow_link_answers_as_stow_rs_does() {
    let d = std::env::temp_dir().join(format!("deploy-parity-stow-{}", std::process::id()));
    let home = d.join("h");
    for dir in [
        ".local/bin",
        ".dotfiles/.config/x",
        ".dotfiles-private/.config/x",
    ] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    std::os::unix::fs::symlink(".dotfiles/.config/x", home.join(".xfold")).unwrap();
    for (link, src) in [
        (".local/bin/t", ".dotfiles/.local/bin/t"),
        (".xfold/t", ".dotfiles-private/.config/x/t"),
        ("AGENTS.md", ".dotfiles-private/AGENTS.md"),
        (".local/bin/t", "no-such-dir/t"),
    ] {
        let (link, src) = (home.join(link), home.join(src));
        let (link, src) = (link.to_string_lossy(), src.to_string_lossy());
        let (ok, out) = bash_rule("stow-link.sh", "stow_link_text", &[&link, &src]);
        assert_eq!(
            ok.then_some(out),
            link_text_for(&link, &src),
            "stow_link_text {link} {src}"
        );
    }
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn the_role_is_the_dotfiles_role_a_machine_env_sets_quoted_or_not() {
    assert_eq!(
        super::role("DOTFILES_ROLE=work\nCLAUDE_ORG=\"Work Org\"\n"),
        "work"
    );
    assert_eq!(super::role("# a comment\nDOTFILES_ROLE=\"work\"\n"), "work");
    assert_eq!(super::role("CLAUDE_ORG=x\n"), "");
    assert_eq!(super::role("DOTFILES_ROLE=personal\n"), "personal");
}
