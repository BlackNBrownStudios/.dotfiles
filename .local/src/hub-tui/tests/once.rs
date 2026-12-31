//! The built `hub --once` on a queue store of its own: it prints its page, never hangs (ar-11140).
// coreutils `timeout` bounds the run, and the queue read is Linux's (memfd).
#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;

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

    let root = std::env::temp_dir().join(format!("hub-once-{}", std::process::id()));
    let (home, queue, path) = (root.join("home"), root.join("queue"), root.join("bin"));
    for d in [&home, &path] {
        std::fs::create_dir_all(d).expect("sandbox");
    }
    item(&queue, "running", "running-item");
    // Finished yesterday: with an earlier day's item inside the memo's window, `--once` lists
    // those days on a second thread. An older one is never read, and the hang never shows.
    let yesterday = hub_core::queue::days_ago(1);
    item(&queue, &format!("done/{yesterday}"), "done-item");

    // What each page says once the queue is read.
    for (tab, read) in [("home", "NEEDS YOU"), ("overview", "1 running")] {
        let out = fleet_base::output(
            Command::new("/usr/bin/timeout")
                .arg(STUCK_S)
                .arg(bin)
                .args(["--once", "--tab", tab])
                .env_clear()
                .env("HOME", &home)
                .env("PATH", &path)
                .env("AGENT_QUEUE_DIR", &queue)
                .env("COLUMNS", "120"),
        )
        .expect("timeout runs");
        assert_ne!(out.status.code(), Some(124), "--tab {tab} hung");
        let page = String::from_utf8_lossy(&out.stdout);
        assert!(page.contains(read), "--tab {tab} printed: {page}");
        // A queue read that failed says so on the page, and would not reach the print.
        assert!(!page.contains("agent-queue"), "--tab {tab} printed: {page}");
    }
    let _ = std::fs::remove_dir_all(&root);
}
