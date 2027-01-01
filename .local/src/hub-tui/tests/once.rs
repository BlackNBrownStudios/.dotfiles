//! The built `hub --once` on a queue store of its own: it prints its page, never hangs.
// coreutils `timeout` bounds the run, and the queue read is Linux's (memfd).
#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;

/// Past this the run is stuck, not slow: there is no external program to wait for.
/// measured: p99 5 ms (20 runs a tab, release build, load 5, 2026-12-22).
const STUCK_S: &str = "60";

/// Writes `queue/<dir>/<slug>.md`: header lines (`more` last), `---`, the body.
fn item(queue: &Path, dir: &str, slug: &str, more: &str) {
    let at = queue.join(dir);
    std::fs::create_dir_all(&at).expect("queue dir");
    let text = format!("slug: {slug}\nproject: p\ntitle: {slug}\n{more}---\nbody\n");
    std::fs::write(at.join(format!("{slug}.md")), text).expect("item");
}

/// The built hub. The queue read finds its libs from the binary's path. Without them it fails
/// before it prints, and a test here would pass without reaching the read it guards.
fn hub() -> &'static Path {
    let bin = Path::new(env!("CARGO_BIN_EXE_hub"));
    assert!(
        bin.ancestors()
            .any(|a| a.ends_with(".local") && a.join("lib").is_dir()),
        "no .local/lib above the binary: {}",
        bin.display()
    );
    bin
}

/// What `hub --once --tab <tab>` printed, with only `root`'s home, queue and bin to read.
fn once(root: &Path, tab: &str) -> String {
    let out = fleet_base::output(
        Command::new("/usr/bin/timeout")
            .arg(STUCK_S)
            .arg(hub())
            .args(["--once", "--tab", tab])
            .env_clear()
            .env("HOME", root.join("home"))
            .env("PATH", root.join("bin"))
            .env("AGENT_QUEUE_DIR", root.join("queue"))
            .env("COLUMNS", "120"),
    )
    .expect("timeout runs");
    assert_ne!(out.status.code(), Some(124), "--tab {tab} hung");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn once_prints_the_pages_that_read_the_queue() {
    let root = std::env::temp_dir().join(format!("hub-once-{}", std::process::id()));
    let (home, queue, path) = (root.join("home"), root.join("queue"), root.join("bin"));
    for d in [&home, &path] {
        std::fs::create_dir_all(d).expect("sandbox");
    }
    item(&queue, "running", "running-item", "");
    // Finished yesterday: with an earlier day's item inside the memo's window, `--once` lists
    // those days on a second thread. An older one is never read, and the hang never shows.
    let yesterday = hub_core::queue::days_ago(1);
    item(&queue, &format!("done/{yesterday}"), "done-item", "");

    // What each page says once the queue is read.
    for (tab, read) in [("home", "NEEDS YOU"), ("overview", "1 running")] {
        let page = once(&root, tab);
        assert!(page.contains(read), "--tab {tab} printed: {page}");
        // A queue read that failed says so on the page, and would not reach the print.
        assert!(!page.contains("agent-queue"), "--tab {tab} printed: {page}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// The Overview reads the board for Home's count and for its Schedules card, and the queue for
/// half its cards: one page asks `notes` for the board once, and lists the queue once even when
/// another session writes the store while it prints.
#[test]
fn a_printed_page_reads_the_board_and_the_queue_once() {
    let root = std::env::temp_dir().join(format!("hub-once-reads-{}", std::process::id()));
    let (queue, bin) = (root.join("queue"), root.join("bin"));
    for d in [&root.join("home"), &bin] {
        std::fs::create_dir_all(d).expect("sandbox");
    }
    item(&queue, "running", "first", "row: p:p-first\n");
    // A `notes` that logs each call; asked for the sizes of the listed rows, it queues an item, so
    // a second list of the queue would ask for p-late.
    let (log, late) = (root.join("calls"), queue.join("running/late.md"));
    agent_core::exec_stub::write_exec(
        &bin.join("notes"),
        &format!(
            "#!/bin/sh\necho \"$*\" >>'{}'\ncase \"$*\" in *--id*) printf 'slug: late\\nproject: p\\ntitle: late\\nrow: p:p-late\\n---\\nbody\\n' >'{}';; esac\necho '{{}}'",
            log.display(),
            late.display()
        ),
    );

    once(&root, "overview");

    let calls = std::fs::read_to_string(&log).expect("notes was called");
    let of = |word: &str| calls.lines().filter(|l| l.contains(word)).count();
    assert_eq!(of("--waiting"), 1, "{calls}");
    // The list ran and the store moved under it, and no list ran after that.
    assert!(of("p-first") > 0 && late.exists(), "{calls}");
    assert_eq!(of("p-late"), 0, "{calls}");
    let _ = std::fs::remove_dir_all(&root);
}
