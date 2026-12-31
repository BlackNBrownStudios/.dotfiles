//! `index`, `search`, `_filter` and the `--pick` picker: a searchable card per session, built by
//! `claude-recall cards`. Its point is the ai-title HISTORY: Claude rewrites a session's title as
//! its subject drifts, so searching any title it carried finds it.
//!
//! Columns: id project updated mtime cwd branch title titles_all first_prompt last_prompt files
//! prs kind. kind is hand, runner (claude -p) or dispatched (claude-recall session_kind); search
//! shows hand only unless --all.

use super::list::{rows_of, what_of};
use super::reg::{self, chars};
use super::Env;
use std::collections::HashSet;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The columns of an index with the kind column; an older one is rebuilt once.
const COLUMNS: usize = 13; // mechanism: the card layout claude-recall writes

fn index_file(env: &Env) -> PathBuf {
    env.root.join("index.tsv")
}

/// Whether `prog` runs: a path that is executable, or a name on PATH.
fn runs(prog: &str) -> bool {
    if prog.contains('/') {
        agent_core::paths::executable(Path::new(prog))
    } else {
        fleet_base::which(prog).is_some()
    }
}

/// `claude-recall cards [args]` into `out`: whether it exited 0.
fn cards(recall: &str, args: &[&str], out: &Path) -> bool {
    let Ok(f) = std::fs::File::create(out) else {
        return false;
    };
    let mut cmd = Command::new(recall);
    cmd.arg("cards").args(args).stdout(f).stderr(Stdio::null());
    fleet_base::status(&mut cmd).is_ok_and(|s| s.success())
}

/// Build the index whole (`rebuild`, or none yet), else card only what changed since its newest
/// mtime and keep the newest row per id. `quiet` says nothing.
#[allow(
    clippy::disallowed_methods,
    reason = "commits the index the recall tool carded into the temp"
)]
pub(crate) fn index(env: &Env, rebuild: bool, quiet: bool) -> i32 {
    let recall = Env::recall();
    if !runs(&recall) {
        if !quiet {
            eprintln!("sessions: {recall} not found (needed to build the index)");
        }
        return 1;
    }
    let _ = std::fs::create_dir_all(&env.root);
    let file = index_file(env);
    let old = std::fs::read_to_string(&file).ok();
    // An index from before the kind column cannot be filtered: rebuild it once.
    let stale = old
        .as_deref()
        .is_some_and(|t| t.lines().next().unwrap_or("").split('\t').count() < COLUMNS);
    let tmp = env.root.join(format!(".index.tsv.{}", std::process::id()));
    if rebuild || stale || old.is_none() {
        if !cards(&recall, &[], &tmp) || std::fs::rename(&tmp, &file).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return 1;
        }
        if !quiet {
            let n = std::fs::read_to_string(&file)
                .unwrap_or_default()
                .lines()
                .count();
            eprintln!("indexed {n} sessions (full build)");
        }
        return 0;
    }
    let Some(n) = refresh(&recall, &old.unwrap_or_default(), &tmp, &file) else {
        let _ = std::fs::remove_file(&tmp);
        return 1;
    };
    let _ = std::fs::remove_file(&tmp);
    if !quiet {
        eprintln!("refreshed {n} session(s)");
    }
    0
}

/// Card what changed since the index's newest mtime into `tmp` and merge it over `old` into
/// `file`, the fresh row of an id kept: how many rows were fresh, None on a failure.
fn refresh(recall: &str, old: &str, tmp: &Path, file: &Path) -> Option<usize> {
    let floor = old
        .lines()
        .map(|l| fleet_base::field(l, 3))
        .filter(|m| !m.is_empty() && m.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|m| m.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    if !cards(recall, &["--since-mtime", &floor.to_string()], tmp) {
        return None;
    }
    let fresh = std::fs::read_to_string(tmp).unwrap_or_default();
    let n = fresh.lines().count();
    if n > 0 {
        // New rows first, so the first seen of an id is the fresh one.
        let mut seen = HashSet::new();
        let mut merged = String::new();
        for l in fresh.lines().chain(old.lines()) {
            if seen.insert(fleet_base::field(l, 0).to_string()) {
                merged.push_str(l);
                merged.push('\n');
            }
        }
        agent_core::files::replace(file, merged).ok()?;
    }
    Some(n)
}

/// The index newest first, built first when there is none and refreshed first unless `cached`:
/// a refresh is a claude-recall run, most of a keystroke's time, so the window opens on the
/// cached index and refreshes once, detached. None when a first build failed.
fn index_rows(env: &Env, cached: bool) -> Option<Vec<String>> {
    let file = index_file(env);
    if !file.exists() {
        eprintln!("sessions: building the index for the first time, one moment...");
        if index(env, false, true) != 0 {
            return None;
        }
    } else if !cached {
        index(env, false, true);
    }
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut rows: Vec<String> = text.lines().map(str::to_string).collect();
    let mtime = |l: &str| -> i64 {
        let d: String = fleet_base::field(l, 3)
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        d.parse().unwrap_or(0)
    };
    rows.sort_by_key(|l| std::cmp::Reverse(mtime(l)));
    Some(rows)
}

/// `id \t rendered row` for each session matching every word of `q` (case-insensitive, anywhere
/// on its card), a human's sessions only unless `all`. fzf runs this on each keystroke, its own
/// matcher off, so typing searches the whole card while the list stays a fixed-width table.
fn filter(env: &Env, cached: bool, all: bool, q: &str) -> Vec<(String, String)> {
    let q = q.to_lowercase();
    let terms: Vec<&str> = q.split_whitespace().collect();
    let live: HashSet<&str> = reg::live().iter().map(|l| l.id.as_str()).collect();
    let Some(rows) = index_rows(env, cached) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for l in &rows {
        let f = |i: usize| fleet_base::field(l, i);
        let kind = f(12);
        if !all && !kind.is_empty() && kind != "hand" {
            continue;
        }
        let hay = [f(0), f(1), f(5), f(7), f(8), f(9), f(10)]
            .join(" ")
            .to_lowercase();
        if !terms.iter().all(|t| hay.contains(t)) {
            continue;
        }
        // A title shows whole; the fallback prompt is capped so it stays one row.
        let what = if f(6) != "-" && !f(6).is_empty() {
            f(6).to_string()
        } else {
            chars(f(8), 80)
        };
        let mark = if live.contains(f(0)) { "o live" } else { "" };
        let id = f(0);
        out.push((
            id.to_string(),
            format!(
                "{id:<8.8}  {:<5}  {mark:<6}  {:<20.20}  {what}",
                reg::ago(f(3)),
                f(1)
            ),
        ));
    }
    out
}

/// `_filter [--cached] [--all] <query>`: the fzf reload.
pub(crate) fn filter_cmd(env: &Env, args: &[String]) -> i32 {
    let mut a = args;
    let cached = a.first().is_some_and(|x| x == "--cached");
    if cached {
        a = &a[1..];
    }
    let all = a.first().is_some_and(|x| x == "--all");
    if all {
        a = &a[1..];
    }
    let mut out = std::io::stdout().lock();
    for (id, row) in filter(env, cached, all, &a.join(" ")) {
        let _ = writeln!(out, "{id}\t{row}");
    }
    0
}

/// `search`: no term opens the window, a term prints a table (scriptable), `-i` opens the window
/// seeded with it; `-a` adds runner and dispatched sessions, `-w` resumes in a new window. A pipe
/// or no fzf always gets the table.
pub(crate) fn search(env: &Env, args: &[String]) -> i32 {
    let (mut interactive, mut window, mut all) = (false, false, false);
    let mut words = Vec::new();
    for a in args {
        match a.as_str() {
            "-w" | "--window" => window = true,
            "-i" | "--interactive" => interactive = true,
            "-a" | "--all" => all = true,
            w => words.push(w.to_string()),
        }
    }
    let q = words.join(" ");
    if q.is_empty() {
        interactive = true;
    }
    if !std::io::stdout().is_terminal() || fleet_base::which("fzf").is_none() {
        interactive = false;
    }
    if !interactive {
        return table(env, all, &q);
    }
    // It opens on the cached index, so the list is there at once, and refreshes the index
    // detached, so closing the popup does not kill it. Not a start:reload: rows reordering under
    // the cursor while you arrow down would resume the wrong session.
    let me = env.me.display().to_string();
    if index_file(env).exists() {
        let mut cmd = Command::new("setsid");
        cmd.args(["-f", &me, "index"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = fleet_base::status(&mut cmd);
    }
    let rows = filter(env, true, all, &q);
    let fzf_args = window_args(&fleet_base::quoted(&me), &q, all);
    let body: String = rows.iter().map(|(id, r)| format!("{id}\t{r}\n")).collect();
    let id = pick(&fzf_args, &body);
    if id.is_empty() {
        return 0;
    }
    let mut a = Vec::new();
    if window {
        a.push("--window".to_string());
    }
    a.push(id);
    super::resume::resume(env, &a)
}

/// The scriptable answer: a fixed-width table of the matches, or how to sweep every message.
fn table(env: &Env, all: bool, q: &str) -> i32 {
    let rows = filter(env, false, all, q);
    if rows.is_empty() {
        eprintln!(
            "No sessions matched '{q}'.\n\nFor a full-text sweep of every message:\n  {} search '{q}'",
            Env::recall()
        );
        return 0;
    }
    println!(
        "{:<8}  {:<5}  {:<6}  {:<20}  WHAT",
        "ID", "AGE", "LIVE", "PROJECT"
    );
    for (_, r) in rows {
        println!("{r}");
    }
    0
}

/// The search window's fzf arguments: its own matcher off, each keystroke a `_filter` reload.
fn window_args(me_q: &str, q: &str, all: bool) -> Vec<String> {
    let all_arg = if all { "--all " } else { "" };
    let hint = if all { "" } else { " | --all shows dispatched" };
    let mut fzf_args = vec![
        "--delimiter=\t".to_string(),
        "--with-nth=2..".into(),
        "--disabled".into(),
        format!("--query={q}"),
        "--wrap".into(),
        format!("--bind=change:reload({me_q} _filter --cached {all_arg}{{q}})"),
        format!(
            "--bind=ctrl-g:execute({} search {{q}} --limit 40 2>&1 | ${{PAGER:-less}} -R)",
            Env::recall()
        ),
        format!("--bind=ctrl-t:execute({me_q} prompts {{1}})"),
    ];
    match crate::panel::layout_args("sessions", "stacked", &format!("{me_q} _layout-next")) {
        Ok(a) => fzf_args.extend(a),
        Err(e) => eprintln!("sessions: {e}"),
    }
    fzf_args.push(format!("--preview={me_q} show {{1}}"));
    fzf_args.push("--prompt=session> ".into());
    fzf_args.push(format!(
        "--header=enter resume | ctrl-t prompts | ctrl-g full-text{hint}"
    ));
    fzf_args
}

/// fzf over `body` with `args`: the first field of the line picked, empty for none.
fn pick(args: &[String], body: &str) -> String {
    let mut cmd = Command::new("fzf");
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped());
    let Ok(mut child) = fleet_base::spawn(&mut cmd) else {
        return String::new();
    };
    if let Some(mut stdin) = child.stdin.take() {
        let body = body.to_string();
        // fzf may exit before reading it all; a broken pipe is no error here.
        std::thread::spawn(move || {
            let _ = stdin.write_all(body.as_bytes());
        });
    }
    let out = child
        .wait_with_output()
        .map(|o| o.stdout)
        .unwrap_or_default();
    let out = String::from_utf8_lossy(&out);
    fleet_base::field(out.lines().next().unwrap_or(""), 0).to_string()
}

/// `--pick`: an fzf picker over every registry's rows; the full id, empty for none. Err when fzf
/// is not installed.
pub(crate) fn pick_id(env: &Env) -> Result<String, ()> {
    if fleet_base::which("fzf").is_none() {
        eprintln!("sessions: fzf not installed");
        return Err(());
    }
    let body: String = rows_of(env, "--all")
        .iter()
        .map(|r| {
            format!(
                "{}\t{:<8}  {:<5}  {:<6}  {:<20.20}  {}\n",
                r.id,
                chars(&r.id, 8),
                reg::ago(&r.updated),
                reg::marker(&r.id),
                r.project,
                what_of(r)
            )
        })
        .collect();
    let args = [
        "--with-nth=2..",
        "--delimiter=\t",
        "--wrap",
        "--prompt=session> ",
    ]
    .map(String::from);
    Ok(pick(&args, &body))
}
