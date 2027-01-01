//! The built `hub --once` on a queue store of its own: it prints its page, never hangs.
// coreutils `timeout` bounds the run, and the queue read is Linux's (memfd).
#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Past this the run is stuck, not slow: there is no external program to wait for.
/// measured: p99 5 ms (20 runs a tab, release build, load 5, 2026-12-22).
const STUCK_S: &str = "60";

/// Writes `queue/<dir>/<slug>.md`: header lines, `---`, the body.
fn item(queue: &Path, dir: &str, slug: &str) {
    let at = queue.join(dir);
    std::fs::create_dir_all(&at).expect("queue dir");
    let text = format!("slug: {slug}\nproject: p\ntitle: {slug}\n---\nbody\n");
    std::fs::write(at.join(format!("{slug}.md")), text).expect("item");
}

/// A home, a queue and a program directory of one test's own.
struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("hub-once-{name}-{}", std::process::id()));
        for d in ["home", "queue", "bin"] {
            std::fs::create_dir_all(root.join(d)).expect("sandbox");
        }
        Self { root }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// Runs `hub --once <args>` on this sandbox alone.
    fn once(&self, args: &[&str]) -> Output {
        let out = fleet_base::output(
            Command::new("/usr/bin/timeout")
                .arg(STUCK_S)
                .arg(env!("CARGO_BIN_EXE_hub"))
                .arg("--once")
                .args(args)
                .env_clear()
                .env("HOME", self.at("home"))
                .env("PATH", self.at("bin"))
                .env("AGENT_QUEUE_DIR", self.at("queue"))
                .env("COLUMNS", "120"),
        )
        .expect("timeout runs");
        assert_ne!(out.status.code(), Some(124), "--once {args:?} hung");
        out
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn once_prints_the_pages_that_read_the_queue() {
    let bin = Path::new(env!("CARGO_BIN_EXE_hub"));
    // The queue read finds its libs from the binary's path. Without them it fails before it
    // prints, and this test would pass without reaching the read it guards.
    assert!(
        bin.ancestors()
            .any(|a| a.ends_with(".local") && a.join("lib").is_dir()),
        "no .local/lib above the binary: {}",
        bin.display()
    );

    let sandbox = Sandbox::new("queue");
    let queue = sandbox.at("queue");
    item(&queue, "running", "running-item");
    // Finished yesterday: with an earlier day's item inside the memo's window, `--once` lists
    // those days on a second thread. An older one is never read, and the hang never shows.
    let yesterday = hub_core::queue::days_ago(1);
    item(&queue, &format!("done/{yesterday}"), "done-item");

    // What each page says once the queue is read.
    for (tab, read) in [("home", "NEEDS YOU"), ("overview", "1 running")] {
        let out = sandbox.once(&["--tab", tab]);
        let page = String::from_utf8_lossy(&out.stdout);
        assert!(page.contains(read), "--tab {tab} printed: {page}");
        // A queue read that failed says so on the page, and would not reach the print.
        assert!(!page.contains("agent-queue"), "--tab {tab} printed: {page}");
    }
}

/// Alerts and the Schedules card both show the open reds, and the read is the page's slowest.
#[test]
fn once_with_no_tab_runs_fleet_bench_reds_once() {
    let sandbox = Sandbox::new("reds");
    let (stub, log) = (
        sandbox.at("bin").join("fleet-bench"),
        sandbox.at("reds.log"),
    );
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = reds ]; then echo \"$*\" >>'{}'; fi\n",
        log.display()
    );
    std::fs::write(&stub, script).expect("stub");
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).expect("stub mode");

    let out = sandbox.once(&[]);
    let page = String::from_utf8_lossy(&out.stdout);
    let runs = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(runs.lines().count(), 1, "ran: {runs:?}, printed: {page}");
}
