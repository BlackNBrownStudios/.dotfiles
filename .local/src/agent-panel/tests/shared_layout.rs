//! agent-panel opens fzf with the preview layout the shell panels use, taken from its one source:
//! `panel-layout.sh args agent-panel` (`.local/src/tmux/`), found under $HOME. HOME here is a temp
//! dir whose `.local/src/tmux` links to this repo's, and a stub `fzf` on PATH logs its argv one
//! per line and exits 130 (aborted), so the chooser runs for real and selects nothing.
//!
//! HOME, PATH and XDG_STATE_HOME are the chooser's whole process's, so the test starts this binary
//! again with them on its command, and the chooser runs there (`alone`).

#![allow(
    clippy::unwrap_used,
    reason = "a failed unwrap in a test helper fails the test that called it"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fzf_argv(log: &Path) -> Vec<String> {
    fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(String::from)
        .collect()
}

/// The temp dir `alone` works in, set by the test that starts it.
const DIR: &str = "SHARED_LAYOUT_DIR";

#[test]
fn fzf_gets_the_layout_the_helper_prints_and_the_one_saved_last() {
    let dir = std::env::temp_dir().join(format!("agent-panel-layout-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let home = dir.join("home");
    fs::create_dir_all(home.join(".local/src")).unwrap();
    let tmux_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmux");
    std::os::unix::fs::symlink(
        tmux_dir.canonicalize().unwrap(),
        home.join(".local/src/tmux"),
    )
    .unwrap();
    let state = dir.join("state");
    let log = dir.join("argv");
    let stub = dir.join("fzf");
    agent_core::exec_stub::write_exec(
        &stub,
        &format!(
            "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' \"$@\" > '{}'\nexit 130\n",
            log.display()
        ),
    );
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "alone", "--ignored"])
        .env(DIR, &dir)
        .env("HOME", &home)
        .env("XDG_STATE_HOME", &state)
        .env_remove("PANEL_LAYOUT")
        .env(
            "PATH",
            format!("{}:{}", dir.display(), std::env::var("PATH").unwrap()),
        )
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// fzf's ARGV holds the three options the helper prints (WANT) with the layout SAVED, and no others like them.
fn assert_shared(argv: &[String], want: &[String], saved: Option<&str>) {
    assert_eq!(want.len(), 3, "{want:?}");
    for line in want {
        assert!(
            argv.contains(line),
            "{saved:?}: fzf argv lacks {line}\n{argv:?}"
        );
    }
    // Only the shared layout sets the preview window and its scroll keys: no second one of
    // agent-panel's own.
    let windows = argv.iter().filter(|a| a.contains("preview-window")).count();
    assert_eq!(windows, 1, "{saved:?}: {argv:?}");
    let scrolls = argv
        .iter()
        .filter(|a| a.contains(":preview-half-page-down"))
        .count();
    assert_eq!(scrolls, 1, "{saved:?}: {argv:?}");
    assert!(want[2].contains("page-down:preview-page-down"), "{want:?}");
    assert!(
        want[1].contains("transform(") && want[1].contains(" next agent-panel)"),
        "{want:?}"
    );
}

#[test]
#[ignore = "run alone by fzf_gets_the_layout_the_helper_prints_and_the_one_saved_last"]
fn alone() {
    let dir = PathBuf::from(std::env::var_os(DIR).expect("run by the test above"));
    let (home, state, log) = (dir.join("home"), dir.join("state"), dir.join("argv"));
    let map = dir.join("map");
    let helper = home.join(".local/src/tmux/panel-layout.sh");
    let helper_says = || -> Vec<String> {
        let out = Command::new(&helper)
            .args(["args", "agent-panel"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(String::from)
            .collect()
    };

    let mut opened = Vec::new();
    for saved in [None, Some("side"), Some("stacked")] {
        if let Some(s) = saved {
            fs::create_dir_all(state.join("panels")).unwrap();
            fs::write(state.join("panels/agent-panel.layout"), format!("{s}\n")).unwrap();
        }
        let picked = agent_panel::fzf::run("hub/a:1\trow", &map, None, None, "").unwrap();
        assert_eq!(picked, None, "an aborted fzf selects nothing");
        let want = helper_says();
        assert_shared(&fzf_argv(&log), &want, saved);
        opened.push(want[0].clone());
    }
    // Negative control: the saved layout really changes what fzf opens with.
    assert!(opened[0].contains("=down,"), "{opened:?}");
    assert!(opened[1].contains("=right,"), "{opened:?}");
    assert_eq!(opened[0], opened[2]);

    // A saved value that is not a layout fails before fzf starts.
    fs::write(state.join("panels/agent-panel.layout"), "bogus\n").unwrap();
    fs::remove_file(&log).unwrap();
    assert!(agent_panel::fzf::run("hub/a:1\trow", &map, None, None, "").is_err());
    assert!(!log.exists(), "fzf ran on an unknown layout");
}
