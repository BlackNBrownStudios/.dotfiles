//! The board and machine reads the bash entry ran itself until P239c (lib/row-facts.sh, lib/hosts.sh, lib/core.sh):
//! `candidates`, `suggest`, `sprint-stalled`, `requested-stalled`, `row-state`, `starved`, `hosts --live` and a hand
//! `start`. Each body runs on the entry pass (entry.rs) after the head; the work is the store op each names.

use super::restorepull::{frame, start_words, store, walk_env};
use super::switch::{load_gates, Pass};
use super::{kickhosts, kickpace, passreads, sys};
use fleet_base::call::{put, say};
use fleet_base::json;
use std::io::Write;
use std::process::{Command, Stdio};

/// TRIAGE_ROUTES as the environment sets it, for a walk's child.
fn routes() -> String {
    fleet_base::env_set("TRIAGE_ROUTES").unwrap_or_default()
}

/// lib/row-facts.sh:81 `candidates`: one JSON line per open row a worker takes that no verdict holds (store walk
/// --mode open over the verdicts in force, judged_keys).
pub(super) fn candidates(pass: &mut Pass, _words: &[&str]) -> Result<i32, String> {
    load_gates(pass)?;
    let today = walk_env(pass)?;
    let judged = match super::candidates::judged_keys() {
        Ok(lines) => lines.join("\n"),
        Err(rc) => return Ok(rc),
    };
    let input = frame(pass, &judged, true);
    let r = store(
        &["walk", "--mode", "open"],
        &input,
        &[("DISPATCH_TODAY", &today), ("OFF_SAY", "1")],
    );
    put(&r.out);
    Ok(r.code)
}

/// `store suggest -- <words>` over the pass's gates and idle pools: the Candidates list (suggest.rs).
pub(super) fn suggest_store(pass: &mut Pass, words: &[&str]) -> Result<i32, String> {
    load_gates(pass)?;
    let today = walk_env(pass)?;
    let routes = routes();
    let input = frame(pass, "", true);
    let mut args = vec!["suggest", "--"];
    args.extend(words);
    let r = store(
        &args,
        &input,
        &[("DISPATCH_TODAY", &today), ("TRIAGE_ROUTES", &routes)],
    );
    put(&r.out);
    Ok(r.code)
}

/// lib/hosts.sh:222 `suggest [--json]`, or with `--write` the snapshot the hub reads (passreads.rs candidates_write).
pub(super) fn suggest(pass: &mut Pass, words: &[&str]) -> Result<i32, String> {
    if words.first() == Some(&"--write") {
        return passreads::candidates_write(pass);
    }
    suggest_store(pass, words)
}

/// lib/row-facts.sh:95 `stalled_read <op> [words]`: a stalled op over the pass's gates (stalled.rs).
fn stalled(pass: &mut Pass, args: &[&str]) -> Result<i32, String> {
    load_gates(pass)?;
    let today = walk_env(pass)?;
    let input = frame(pass, "", false);
    let r = store(args, &input, &[("DISPATCH_TODAY", &today)]);
    put(&r.out);
    Ok(r.code)
}

/// `sprint-stalled`: each open sprint's rows that no session moves.
pub(super) fn sprint_stalled(pass: &mut Pass, _words: &[&str]) -> Result<i32, String> {
    stalled(pass, &["sprint-stalled"])
}

/// `requested-stalled`: the human's requests that no session moves, over the notes ingest.
pub(super) fn requested_stalled(pass: &mut Pass, _words: &[&str]) -> Result<i32, String> {
    let ingest = pass.pace.notes_ingest.clone();
    stalled(pass, &["requested-stalled", "--ingest", &ingest])
}

/// lib/row-facts.sh:105 `row-state --dry-run [--json]`: each open agent row's Board contract state (rowstate.rs).
pub(super) fn row_state(pass: &mut Pass, words: &[&str]) -> Result<i32, String> {
    let mut args = vec!["row-state", "--"];
    args.extend(words);
    passreads::row_state_read(pass, &args)
}

/// A state file a probe reads and writes: the environment's, else `name` in the dispatch state dir.
fn state_file(k: &str, name: &str) -> String {
    fleet_base::env_set(k).unwrap_or_else(|| format!("{}/{name}", sys::state()))
}

/// The run units free at the last pass's end, from its headroom snapshot while it is younger than DISPATCH_KEPT_MIN:
/// its free slots (none below 0) plus the workers' free units. Empty when the snapshot is stale or unread.
fn free_units(headroom: &str) -> String {
    let min = fleet_base::env_set("DISPATCH_KEPT_MIN")
        .and_then(|v| v.parse().ok())
        .unwrap_or(super::hosts::KEPT_MIN);
    let Some(hr) = super::status::kept(std::path::Path::new(headroom), min)
        .and_then(|t| json::parse(t.trim()))
    else {
        return String::new();
    };
    let slots = hr.at("slots_free").as_f64().unwrap_or(0.0).max(0.0);
    let workers = hr.at("workers_free").as_f64().unwrap_or(0.0);
    format!("{}", (slots + workers) as i64)
}

/// The runnable queue in a file of its own for `store starved --queue-file`, removed when this drops: in the
/// command's scratch dir, else the temp dir, made new so no file of another user is read.
struct QueueFile(std::path::PathBuf);

impl QueueFile {
    fn write(scratch: &str, queue: &str) -> Result<QueueFile, String> {
        let dir = if scratch.is_empty() {
            std::env::temp_dir()
        } else {
            scratch.into()
        };
        let path = dir.join(format!("fleet-dispatch-starved.{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| format!("starved: {}: {e}", path.display()))?;
        let file = QueueFile(path);
        f.write_all(queue.as_bytes())
            .map_err(|e| format!("starved: {}: {e}", file.0.display()))?;
        Ok(file)
    }
}

impl Drop for QueueFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The pass's facts the starved probe reads, each as its flag's text.
struct StarvedFacts {
    queue: String,
    qrc: String,
    room: String,
    why: String,
    held: &'static str,
    promote: &'static str,
    live: String,
    free: String,
    started: String,
}

/// The runnable queue (rc 1 when unread), the account room, the gate's words, the stage holds, the live counts,
/// the free run units and the last start.
fn starved_facts(pass: &mut Pass) -> StarvedFacts {
    let (queue, qrc) = match super::kickcycle::runnable(pass, false) {
        Ok(items) => (
            items
                .iter()
                .map(json::Value::to_json)
                .collect::<Vec<_>>()
                .join("\n"),
            0,
        ),
        Err(e) => {
            say(sys::TOOL, &e);
            (String::new(), 1)
        }
    };
    let room = kickpace::acct_room(pass).to_string();
    let why = kickpace::gate(pass).unwrap_or_else(|e| {
        say(sys::TOOL, &e);
        String::new()
    });
    let flag = |b: bool| if b { "1" } else { "0" };
    let live = kickpace::live_counts(pass).map_or_else(String::new, |v| v.to_json());
    let (_, record) = super::snap::record(&pass.pace.scratch, &pass.pace.notes_ingest);
    StarvedFacts {
        queue,
        qrc: qrc.to_string(),
        room,
        why,
        held: flag(super::verbs::held("dispatch")),
        promote: flag(super::verbs::held("promote")),
        live,
        free: free_units(&pass.pace.headroom),
        started: super::pace::last_run_start(&json::values(&record))
            .map_or_else(String::new, |e| e.to_string()),
    }
}

/// lib/row-facts.sh:119 `starved_run`: the starved probe (starved.rs, `store starved`) over the pass's facts
/// (starved_facts). rc 1 when something is starved.
pub(super) fn starved(pass: &mut Pass, _words: &[&str]) -> Result<i32, String> {
    load_gates(pass)?;
    let f = starved_facts(pass);
    let store_root = agent_core::store::root().display().to_string();
    let queue_dir = agent_core::store::env_dir("AGENT_QUEUE_DIR", "queue")
        .display()
        .to_string();
    let (min, fresh) = (pass.pace.starved_min.clone(), pass.pace.ask_fresh_h.clone());
    let file = QueueFile::write(&pass.pace.scratch, &f.queue)?;
    let file_s = file.0.display().to_string();
    #[rustfmt::skip]
    let args = [
        "starved", "--min", &min, "--fresh-h", &fresh, "--queue-file", &file_s, "--queue-rc", &f.qrc,
        "--gate", &f.why, "--room", &f.room, "--live-counts", &f.live, "--free", &f.free,
        "--started", &f.started, "--promote-held", f.promote, "--held", f.held,
        "--store-root", &store_root, "--queue-dir", &queue_dir,
    ];
    let today = walk_env(pass)?;
    let records = [
        ("FILL_HELD_REC", state_file("FILL_HELD_REC", "fill-held")),
        ("TRAINEE_DRY", state_file("TRAINEE_DRY", "trainee-dry")),
        ("STARVED_REC", state_file("STARVED_REC", "starved.json")),
        ("ITEM_SKIPS", sys::item_skips()),
    ];
    let input = frame(pass, "", false);
    let mut env: Vec<(&str, &str)> = vec![("DISPATCH_TODAY", &today)];
    env.extend(pass.row_env.pairs());
    env.extend(records.iter().map(|(k, v)| (*k, v.as_str())));
    let r = store(&args, &input, &env);
    put(&r.out);
    Ok(r.code)
}

/// lib/hosts.sh:190 `hosts --live [--json]`: every machine read now, with the lease status and, without --json,
/// the queued items no worker can take (route.rs unplaced).
pub(super) fn hosts_live(pass: &mut Pass, words: &[&str]) -> Result<i32, String> {
    let json = words.contains(&"--json");
    let cfg = fleet_store::hosts::Cfg::from_env();
    match &cfg.timing {
        Ok(t) => {
            fleet_store::hosts::fetch(&cfg, t.fetch_secs);
        }
        Err(e) => say(sys::TOOL, e),
    }
    if !json {
        lease_status();
    }
    passreads::probe_hosts(pass)?;
    let queue = kickpace::active_items(pass)?;
    let rows = kickhosts::live_rows(pass, &queue)?;
    if rows.trim().is_empty() {
        if !json {
            let inv = fleet_store::hosts::inventory(&cfg).unwrap_or_else(|| "the inventory".into());
            say(sys::TOOL, &format!("no fleet workers in {inv}"));
        }
        return Ok(0);
    }
    if json {
        put(&format!("{}\n", rows.trim_end_matches('\n')));
        return Ok(0);
    }
    put(&store(&["hosts-text"], &rows, &[]).out);
    pass.place.queue = queue;
    pass.round.acct_rc = kickpace::acct_room(pass);
    put(&passreads::place_routed(pass, &["unplaced"])?);
    Ok(0)
}

/// `fleet-lease status 2>&1`: the lease line, its complaints on stdout with it.
fn lease_status() {
    use std::os::fd::AsFd;
    let _ = std::io::stdout().flush();
    let mut cmd = Command::new(fleet_store::hosts::lease_tool());
    cmd.arg("status");
    if let Ok(fd) = std::io::stdout().as_fd().try_clone_to_owned() {
        cmd.stderr(Stdio::from(fd));
    }
    let _ = fleet_base::status(&mut cmd);
}

/// lib/core.sh:152 `start_session` as a hand `start` runs it: `store start -- <words>` over the machine table,
/// its stdout and stderr this command's own (a tmux server it starts inherits no pipe of ours), its exit ours.
pub(super) fn start(pass: &mut Pass, words: &[&str]) -> Result<i32, String> {
    let today = walk_env(pass)?;
    let (table, env) = super::kickround::place_input(pass);
    let mut cmd = Command::new(sys::own_tool()); // this binary, as every store call runs it: no PATH lookup
    cmd.arg("store")
        .args(start_words(pass.dry, words))
        .envs(env.iter().map(|(k, v)| (*k, v.as_str())))
        .env(
            "START_PULL",
            fleet_base::env_set("START_PULL").unwrap_or_default(),
        )
        .env("ITEM_SKIPS", sys::item_skips())
        .env("DISPATCH_TODAY", &today)
        .stdin(Stdio::piped());
    let mut child = fleet_base::spawn(&mut cmd).map_err(|e| format!("start: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // A start that ends before it reads the table is its own answer, which its exit gives.
        let _ = stdin.write_all(table.as_bytes());
    }
    let status = child.wait().map_err(|e| format!("start: {e}"))?;
    Ok(status.code().unwrap_or(1))
}
