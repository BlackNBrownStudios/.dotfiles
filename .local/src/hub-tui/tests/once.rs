//! The built `hub --once` on a queue store of its own: it prints its page, never hangs (ar-11140).

use std::path::Path;
use std::process::Command;

/// The page reads in under a second here, with no external program to run; past this it is stuck.
const STUCK_S: &str = "60";

/// Writes `queue/<dir>/<slug>.md`, an item filed yesterday or earlier.
fn item(queue: &Path, dir: &str, slug: &str) {
    let at = queue.join(dir);
    std::fs::create_dir_all(&at).expect("queue dir");
    let text = format!("---\nslug: {slug}\nproject: p\ntitle: {slug}\n---\nbody\n");
    std::fs::write(at.join(format!("{slug}.md")), text).expect("item");
}

#[test]
fn once_prints_the_pages_that_read_the_queue() {
    let bin = Path::new(env!("CARGO_BIN_EXE_hub"));
    // The queue read finds its libs from the binary's path. Without them it fails before it
    // prints, and this test would pass without reaching the read it guards.
    let lib = bin.ancestors().nth(5).expect("checkout/.local").join("lib");
    assert!(
        lib.is_dir(),
        "no shared lib above the binary: {}",
        lib.display()
    );

    let root = std::env::temp_dir().join(format!("hub-once-{}", std::process::id()));
    let (home, queue, path) = (root.join("home"), root.join("queue"), root.join("bin"));
    for d in [&home, &path] {
        std::fs::create_dir_all(d).expect("sandbox");
    }
    item(&queue, "running", "running-item");
    // A finished item from an earlier day: the read `--once` makes on a second thread.
    item(&queue, "done/2020-01-01", "done-item");

    for tab in ["home", "overview"] {
        let out = Command::new("/usr/bin/timeout")
            .arg(STUCK_S)
            .arg(bin)
            .args(["--once", "--tab", tab])
            .env_clear()
            .env("HOME", &home)
            .env("PATH", &path)
            .env("AGENT_QUEUE_DIR", &queue)
            .env("COLUMNS", "120")
            .output()
            .expect("timeout runs");
        assert_ne!(out.status.code(), Some(124), "--tab {tab} hung");
        let page = String::from_utf8_lossy(&out.stdout);
        assert!(page.contains("NEEDS YOU"), "--tab {tab} printed: {page}");
    }
    let _ = std::fs::remove_dir_all(&root);
}
