//! `fleet-bench landing [--json]` and `fleet-bench landing score`: the queue items' landing
//! estimate (queue/landing.rs) as the newest night scored it, and the nightly step that scores it
//! (nightly-measure's `landing-score`), one line per project appended to the bench dir's
//! `landing.jsonl`. The score declares its outcome under `AGENTCTL_NAME` (agentctl-steps reads a
//! step that declares none as STALLED).

use super::conf;
use super::io::{self, Cache};
use super::review::outcome;
use crate::bench::board;
use fleet_store::queue::landing::{self, Item};
use std::io::Write;

/// `fleet-bench landing ...`.
pub fn verb(args: &[String]) -> i32 {
    let usage = || {
        io::say("usage: fleet-bench landing [--json] | landing score");
        2
    };
    let dir = match conf::bench_dir() {
        Ok(d) => d,
        Err(e) => {
            io::say(&e);
            return 1;
        }
    };
    match args {
        [] => show(&dir, false),
        [j] if j == "--json" => show(&dir, true),
        [s] if s == "score" => score(&dir),
        _ => usage(),
    }
}

fn show(dir: &std::path::Path, json: bool) -> i32 {
    let scores = landing::newest(dir);
    if json {
        let lines: Vec<String> = scores.values().map(|s| s.to_json()).collect();
        io::out(&format!("[{}]\n", lines.join(",")));
        return 0;
    }
    if scores.is_empty() {
        io::out("no night has scored the landing estimate yet (fleet-bench landing score)\n");
        return 0;
    }
    let mut text = String::from("project  shown  usual  85%  landed by 85% (n)  by usual (n)\n");
    for s in scores.values() {
        let h = |f: fn(&landing::Est) -> i64| {
            s.now
                .map_or("-".into(), |e| format!("{:.1}h", f(&e) as f64 / 3600.0))
        };
        let pct = |k: usize, n: usize| match n {
            0 => "-".to_string(),
            n => format!("{}%", k * 100 / n),
        };
        text += &format!(
            "{}  {}  {}  {}  {} ({})  {} ({})\n",
            s.project,
            if s.shown() { "yes" } else { "no estimate" },
            h(|e| e.usual_s),
            h(|e| e.p85_s),
            pct(s.by_p85, s.n),
            s.n,
            pct(s.by_usual, s.n_usual),
            s.n_usual,
        );
    }
    io::out(&text);
    0
}

/// Score every project at now over the queue's last 21 days (the 14 scored and the 7 the first
/// one's estimate reads), append the night's lines and declare the outcome: FAILED when it could
/// not, NOOP when the window holds no item, WORKED otherwise.
fn score(dir: &std::path::Path) -> i32 {
    match scored(dir) {
        Err(e) => {
            io::say(&e);
            outcome("FAILED", &e);
            1
        }
        Ok((n, msg)) => {
            io::out(&format!("{msg}\n"));
            outcome(if n == 0 { "NOOP" } else { "WORKED" }, &msg);
            0
        }
    }
}

/// The night's scoring: the projects scored and its line, or why it failed.
fn scored(dir: &std::path::Path) -> Result<(usize, String), String> {
    let now = io::now();
    let cache = Cache::open()?;
    let mut argv = io::words(&conf::get("BENCH_ALL_ITEMS_CMD"));
    let since = now - landing::SCORE_S - landing::WINDOW_S;
    argv.extend([
        "--since".into(),
        fleet_base::clock::local_day(since),
        "--brief".into(),
    ]);
    let items = match cache.read(&argv) {
        (0, text) => board::values_in(&text, "the queue"),
        (rc, _) => Err(format!("exit {rc}")),
    };
    let items: Vec<Item> = items
        .map_err(|e| format!("landing score: the agent queue is unreadable: {e}"))?
        .iter()
        .filter_map(Item::of)
        .collect();
    let scores = landing::score(&items, now);
    let text: String = scores.iter().map(|s| s.to_json() + "\n").collect();
    let path = dir.join(landing::FILE);
    let wrote = std::fs::create_dir_all(dir)
        .and_then(|_| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
        })
        .and_then(|mut f| f.write_all(text.as_bytes()));
    wrote.map_err(|e| format!("landing score: {}: {e}", path.display()))?;
    let shown = scores.iter().filter(|s| s.shown()).count();
    let msg = format!(
        "landing: {} projects scored, {shown} shown, into {}",
        scores.len(),
        path.display()
    );
    Ok((scores.len(), msg))
}
