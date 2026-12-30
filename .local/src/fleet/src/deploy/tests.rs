//! The stow-ignore matcher, the link texts stow writes, and the crate-link test. Every ignore rule
//! here was re-derived against GNU Stow 2.4.1 (`stow -v3 --simulate` over a fixture package): get
//! one slightly too wide and a mirror goes unrepaired, too narrow and a README is demanded in $HOME.
//! README.md, .gitignore and .stow-local-ignore are tracked in both repos and are only not a
//! dual-ownership conflict because both lists ignore all three.

use super::ignore::Ignore;
use super::skills::relative_to;
use super::stow::{crate_borrow, crate_links, crate_target, link_text_for};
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
    use std::os::unix::fs::PermissionsExt;
    crate::test_util::write(
        p,
        &format!("#!/bin/sh\n[ \"$1\" = --version ] && exit {rc}\necho {name}\n"),
    );
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn crate_borrow_keeps_a_build_that_runs_and_replaces_one_that_does_not() {
    let s = crate::test_util::Scratch::new("crate-borrow");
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
