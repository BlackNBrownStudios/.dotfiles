//! research-pick: the nightly research stage, called from agentctl-dream. No model.
//!
//! The roster (`RESEARCH_FACETS`, JSON) lists the facets of the stack worth a deep look: a repo, the
//! paths inside it, the lenses to use and the board its findings go to. Each night the stalest facet,
//! weighted by recent churn, becomes one agent-queue add (`from: research:<id>`) that runs `/rigor
//! /stack-review research`. A script may not queue (QUEUE.md "Admission"), so the add files a board
//! row that fleet-dispatch promotes and starts when an account has room. While a research item is
//! still queued, running or in review, or a picked row has started on its board, nothing new is
//! filed. A picked row still open holds only its own facet, and the next stalest facet is filed
//! behind it (ar-4979): one row a night, at most one open row per facet, so the roster's size bounds
//! how many dispatch can start together. The roster grows by rows: a project-map project that no
//! facet covers and the roster does not exclude gets one "add a facet" row on the agent-runtime
//! board, for the human to accept or exclude. A full board does not hold it.
//!
//! picks.jsonl under `RESEARCH_DIR` is the record of what was picked, when, and the board row it
//! went to; this is its only writer.

use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const USAGE: &str =
    "research-pick: the nightly research stage, called from agentctl-dream. No model.

  research-pick run [--dry-run]   queue tonight's research item and at most one coverage row
  research-pick rank              the ranking, one facet per line, nothing written";

/// The staleness of a facet never picked, in days.
// mechanism: the rank's scale (bash had it fixed, no override); a facet never picked outranks a stale one
const RESEARCH_NEVER_DAYS: i64 = 60;
/// The window recent commits are counted over, in days.
// mechanism: the rank's churn window (bash had it fixed, no override), not a limit work waits on
const RESEARCH_CHURN_DAYS: i64 = 14;
/// The tags every research item carries: `interrupt`, so a locked sprint takes the row into its
/// window, not the next one; one a night and none while one is in flight bounds what that lane takes.
const TAGS: &str = "research interrupt";

/// A status line on stderr, `research-pick: <text>` (say.sh with SAY_PREFIX); SAY_QUIET=1 drops it.
fn say(msg: &str) {
    if fleet_base::var("SAY_QUIET") != "1" {
        eprintln!("research-pick: {msg}");
    }
}

/// A leading `~` as `$HOME`, as `${p/#\~/$HOME}` reads it.
fn expand(p: &str) -> String {
    match p.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", agent_core::session::home().display()),
        None => p.to_string(),
    }
}

struct Ctx {
    facets_file: PathBuf,
    map_file: PathBuf,
    picks: PathBuf,
    dir: PathBuf,
    dry: bool,
}

impl Ctx {
    fn new() -> Result<Ctx, String> {
        let dir = match fleet_base::env_set("RESEARCH_DIR") {
            Some(d) => PathBuf::from(d),
            None => agent_core::store_write_dir!("research").map_err(|e| format!("{e:#}"))?,
        };
        let facets_file = fleet_base::env_set("RESEARCH_FACETS").map_or_else(
            || agent_core::session::home().join(".config/agentctl/research-facets.json"),
            PathBuf::from,
        );
        let map_file =
            fleet_base::env_set("RESEARCH_MAP").map_or_else(project_map::map_path, PathBuf::from);
        Ok(Ctx {
            facets_file,
            map_file,
            picks: dir.join("picks.jsonl"),
            dir,
            dry: false,
        })
    }

    fn roster(&self) -> Option<Value> {
        json::parse(&std::fs::read_to_string(&self.facets_file).ok()?)
    }

    fn map(&self) -> Option<Value> {
        json::parse(&std::fs::read_to_string(&self.map_file).ok()?)
    }
}

/// `research-pick <verb>`: the exit code.
pub fn run(args: &[String]) -> i32 {
    let mut ctx = match Ctx::new() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("research-pick: {e}");
            return 2;
        }
    };
    match args.first().map(String::as_str) {
        Some("run") => nightly_run(&mut ctx, &args[1..]),
        Some("rank") => {
            println!("score\tfacet\tstale\tchurn");
            let roster = ctx.roster().unwrap_or(Value::Null);
            for r in rank(&ctx, &roster) {
                println!("{}", r.line());
            }
            0
        }
        _ => {
            println!("{USAGE}");
            2
        }
    }
}

/// One ranked facet.
struct Ranked {
    score: i64,
    id: String,
    stale: i64,
    churn: i64,
}

impl Ranked {
    fn line(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}",
            self.score, self.id, self.stale, self.churn
        )
    }
}

/// The picks record's values up to its first unreadable text, as jq reads a file it stops on.
fn pick_values(ctx: &Ctx) -> Vec<Value> {
    std::fs::read_to_string(&ctx.picks)
        .map(|t| json::values(&t))
        .unwrap_or_default()
}

/// The epoch day `facet` was last filed.
fn last_pick(picks: &[Value], facet: &str) -> Option<i64> {
    picks
        .iter()
        .filter(|p| p.at("facet").as_str() == Some(facet))
        .filter_map(|p| p.at("day").as_f64())
        .map(|d| d as i64)
        .max()
}

/// Commits touching `paths` of `repo` over the churn window, 0 when git cannot say.
fn churn(repo: &str, paths: &[String]) -> i64 {
    let (rc, out) = fleet_base::code_and_out(
        Command::new("git")
            .args(["-C", repo, "rev-list", "--count"])
            .arg(format!("--since={RESEARCH_CHURN_DAYS} days ago"))
            .args(["HEAD", "--"])
            .args(paths)
            .stderr(Stdio::null()),
    );
    if rc != 0 {
        return 0;
    }
    out.trim().parse().unwrap_or(0)
}

/// 1 + the commit count's bit length, so churn raises a facet on a log scale (1054 commits weighs
/// 12, 15 weighs 5) and one busy repo cannot starve the rest.
fn weight(n: i64) -> i64 {
    1 + (64 - n.max(0).leading_zeros()) as i64
}

/// Every facet with a repo on disk, best first: score is staleness * weight(churn), so an untouched
/// facet still rises with age and a busy one rises faster. Ties go to the lower id.
fn rank(ctx: &Ctx, roster: &Value) -> Vec<Ranked> {
    let today = fleet_base::clock::now() / 86400;
    let picks = pick_values(ctx);
    let mut out: Vec<Ranked> = Vec::new();
    for f in roster.at("facets").items() {
        let id = f.at("id").text();
        let repo = expand(&f.at("repo").text());
        if !Path::new(&repo).is_dir() {
            say(&format!("{id}: no repo at {repo}, skipped"));
            continue;
        }
        let mut paths: Vec<String> = f.at("paths").items().iter().map(Value::text).collect();
        if paths.is_empty() {
            paths.push(".".into());
        }
        let stale = last_pick(&picks, &id).map_or(RESEARCH_NEVER_DAYS, |l| today - l);
        let churn = churn(&repo, &paths);
        out.push(Ranked {
            score: stale * weight(churn),
            id,
            stale,
            churn,
        });
    }
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    out
}

/// The facet with id `id`.
fn facet<'a>(roster: &'a Value, id: &str) -> &'a Value {
    roster
        .at("facets")
        .items()
        .iter()
        .find(|f| f.at("id").text() == id)
        .unwrap_or(&Value::Null)
}

/// The research item's task; stack-review's `research` verb reads it.
fn task_text(f: &Value) -> String {
    let paths: Vec<String> = f.at("paths").items().iter().map(Value::text).collect();
    let scope = if paths.is_empty() {
        String::new()
    } else {
        format!(" {}", paths.join(" "))
    };
    let lenses: Vec<String> = match f.at("lenses") {
        Value::Null | Value::Bool(false) => vec!["all".into()],
        l => l.items().iter().map(Value::text).collect(),
    };
    format!(
        "/rigor /stack-review research {}{scope}, lenses: {}; findings on the {} agent board tagged #research/{}",
        f.at("repo").text(),
        lenses.join(", "),
        f.at("board").text(),
        f.at("id").text()
    )
}

/// The project-map name of the facet's repo, so the session's worktree is cut there; the facet's
/// board when the map has no exact entry.
fn item_project(ctx: &Ctx, f: &Value) -> String {
    let repo = expand(&f.at("repo").text());
    ctx.map()
        .and_then(|m| {
            Some(m.at("paths").at(&repo))
                .filter(|v| v.truthy())
                .map(Value::text)
        })
        .unwrap_or_else(|| f.at("board").text())
}

/// The `<board>:<id>` of the first `held <slug> -> <board>:<id>` line of an add the board took.
fn held_row(out: &str) -> Option<String> {
    out.lines().find_map(|l| {
        let rest = l.strip_prefix("held ")?;
        let (_, after) = rest.split_once(' ')?;
        let target = after.strip_prefix("-> ")?;
        let row = target.split(' ').next().unwrap_or("");
        row.contains(':').then(|| row.to_string())
    })
}

/// Queue the facet's research item as research-<id> (a slug cut from the task text is the same 40
/// characters for every facet in one checkout). Ok("") when queued; Ok(row) when the board took it
/// (exit 5, QUEUE.md "Admission"), its `<board>:<id>` from the `held` line, which in_flight
/// watches (open, it holds this facet; started, the lane), because the item dispatch promotes it to
/// carries the row's slug; or `-` when the add printed no row (the outbox took it, and inbox-triage
/// files it). --repeat: a facet picked again reuses its slug, whose last item finished ok; this pick
/// is new work under it. The add runs as AGENTCTL_NAME=research-pick, so the row is research-pick's
/// (under dream it read as dream).
fn queue(ctx: &Ctx, roster: &Value, id: &str) -> Result<String, ()> {
    let f = facet(roster, id);
    let (project, task) = (item_project(ctx, f), task_text(f));
    if ctx.dry {
        println!("would queue [{project}] --tags \"{TAGS}\" {task}");
        return Ok(String::new());
    }
    let out = fleet_base::output(
        Command::new("agent-queue")
            .env("AGENTCTL_NAME", "research-pick")
            .args(["add", "--project", &project])
            .arg("--from")
            .arg(format!("research:{id}"))
            .args(["--tags", TAGS, "--repeat", "--slug"])
            .arg(format!("research-{id}"))
            .arg("--title")
            .arg(format!("research({id})"))
            .args(["--", &task])
            .stdin(Stdio::null()),
    );
    let (rc, text) = match out {
        Ok(o) => (
            fleet_base::rc_of(o.status),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        ),
        Err(e) => (127, format!("agent-queue: {e}")),
    };
    match rc {
        0 => Ok(String::new()),
        5 => Ok(held_row(&text).unwrap_or_else(|| "-".into())),
        _ => {
            let last = text.trim_end_matches('\n').lines().last().unwrap_or("");
            say(&format!(
                "{id}: nothing queued, agent-queue add failed: {last}"
            ));
            Err(())
        }
    }
}

/// Each research item still queued, running or in review as `<slug> <from>`, and each picked board
/// row dispatch has started (doing, under the item it promoted it to, whose slug and from are the
/// row's, not research-<id>) as `<id> board row on <project>, <state>`; those hold the lane. A picked
/// row still open is only filed, so it is `open<TAB><facet>` and holds that facet alone (ar-4979:
/// ar-4274, open from 11-21, held every facet for days). Err when the queue, the board while a pick
/// has a row, or the picks record (text that is not JSON, a picked row with no facet) cannot be
/// read, which queues nothing: an unknown queue might already hold one.
fn in_flight(ctx: &Ctx) -> Result<Vec<String>, ()> {
    let (rc, out) = fleet_base::code_and_out(
        Command::new("agent-queue")
            .args(["list", "--json", "--state", "active"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    if rc != 0 {
        return Err(());
    }
    let mut lines: Vec<String> = json::values(&out)
        .iter()
        .filter(|it| it.str_at("from").starts_with("research:"))
        .map(|it| format!("{} {}", it.at("slug").text(), it.at("from").text()))
        .collect();
    let Ok(text) = std::fs::read_to_string(&ctx.picks) else {
        return Ok(lines);
    };
    let rows = picked_rows(&text)?;
    if !rows.is_empty() {
        lines.extend(board_lines(&rows)?);
    }
    Ok(lines)
}

/// The picks log's last facet per board row (`project:id`); Err for a pick with a row and no facet.
fn picked_rows(text: &str) -> Result<Vec<(String, Value)>, ()> {
    let mut rows: Vec<(String, Value)> = Vec::new();
    for p in json::slurp(text, "picks").map_err(|_| ())? {
        let row = p.str_at("row");
        if !row.contains(':') {
            continue;
        }
        if matches!(p.at("facet"), Value::Null) {
            return Err(());
        }
        rows.retain(|(r, _)| r != row);
        rows.push((row.to_string(), p.at("facet").clone()));
    }
    Ok(rows)
}

/// Each picked row as the board has it: `open<TAB><facet>` while open, else the line that says it
/// is in flight. Err when the board cannot be read.
fn board_lines(rows: &[(String, Value)]) -> Result<Vec<String>, ()> {
    let (rc, out) = fleet_base::code_and_out(
        Command::new("notes")
            .args(["board", "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    if rc != 0 || out.is_empty() {
        return Err(());
    }
    let board = json::parse(&out).unwrap_or(Value::Null);
    let mut lines = Vec::new();
    for r in board.at("rows").items() {
        let key = format!("{}:{}", r.at("project").text(), r.at("id").text());
        let Some((_, facet)) = rows.iter().find(|(k, _)| *k == key) else {
            continue;
        };
        if r.at("state").as_str() == Some("open") {
            lines.push(format!("open\t{}", facet.text()));
        } else {
            let (id, proj, state) = (
                r.at("id").text(),
                r.at("project").text(),
                r.at("state").text(),
            );
            lines.push(format!("{id} board row on {proj}, {state}"));
        }
    }
    Ok(lines)
}

/// A project's roster row cause, `roster:<project>`, each byte notes' cause alphabet lacks as `_`.
fn roster_cause(name: &str) -> String {
    let c: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || "._@-".contains(ch) {
                ch
            } else {
                '_'
            }
        })
        .collect();
    format!("roster:{}", c.replace("--", "-_"))
}

/// File one row on `board` with its cause: the exit of notes, 0 filed, 3 that cause's row is open
/// (whatever the board or cleanup made of its title), 4 sent to the outbox, else failed.
fn add(ctx: &Ctx, board: &str, text: &str, cause: &str) -> i32 {
    if ctx.dry {
        println!("would file [{board}] {text}");
        return 0;
    }
    match fleet_base::status(
        Command::new("notes")
            .args(["ptask", board, "--owner", "agent", "add", text])
            .args(["--origin", "research-pick", "--cause", cause])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    ) {
        Ok(s) => fleet_base::rc_of(s),
        Err(_) => 127,
    }
}

/// Project-map projects on disk that no facet's repo lies in or under and the roster does not
/// exclude, as (name, path) in the map's order; Err when the roster or the map is unread.
fn uncovered(ctx: &Ctx, roster: &Value) -> Result<Vec<(String, String)>, ()> {
    let map = ctx.map().ok_or(())?;
    let Value::Obj(paths) = map.at("paths") else {
        return Err(());
    };
    let repos: Vec<String> = roster
        .at("facets")
        .items()
        .iter()
        .map(|f| format!("{}/", expand(&f.at("repo").text())))
        .collect();
    let exclude = roster.at("exclude").items();
    Ok(paths
        .iter()
        .map(|(path, name)| (name.text(), path.clone()))
        .filter(|(name, path)| {
            Path::new(path).is_dir()
                && !exclude.iter().any(|e| e.as_str() == Some(name.as_str()))
                && !repos.iter().any(|r| r.starts_with(&format!("{path}/")))
        })
        .collect())
}

fn nightly_run(ctx: &mut Ctx, args: &[String]) -> i32 {
    for a in args {
        match a.as_str() {
            "--dry-run" => ctx.dry = true,
            other => {
                say(&format!("unknown flag {other}"));
                return 2;
            }
        }
    }
    let facets_file = ctx.facets_file.display().to_string();
    if !ctx.facets_file.is_file() {
        say(&format!("no roster at {facets_file}, nothing to pick"));
        return 0;
    }
    let roster = match ctx.roster() {
        Some(r) if matches!(r.at("facets"), Value::Arr(_)) => r,
        _ => {
            say(&format!("roster {facets_file} is not {{facets: [...]}}"));
            return 1;
        }
    };
    let _ = std::fs::create_dir_all(&ctx.dir);
    pick(ctx, &roster);
    cover(ctx, &roster);
    0
}

/// Tonight's pick: the best-ranked facet no open picked row holds, unless research is in flight.
fn pick(ctx: &Ctx, roster: &Value) {
    let Ok(flight) = in_flight(ctx) else {
        say(&format!(
            "the queue, the board holding the last pick's row, or {} could not be read, nothing queued",
            ctx.picks.display()
        ));
        return;
    };
    if let Some(busy) = flight.iter().find(|l| fleet_base::field(l, 0) != "open") {
        say(&format!(
            "research item still in flight, nothing queued: {busy}"
        ));
        return;
    }
    let held: Vec<&str> = flight.iter().map(|l| fleet_base::field(l, 1)).collect();
    let ranked = rank(ctx, roster);
    let Some(top) = ranked.iter().find(|r| !held.contains(&r.id.as_str())) else {
        if ranked.is_empty() {
            say("no facet to queue: the roster lists none on disk");
        } else {
            say(&format!(
                "no facet to queue: each one on disk has a picked row still open on its board ({})",
                held.join(" ")
            ));
        }
        return;
    };
    let Ok(row) = queue(ctx, roster, &top.id) else {
        return;
    };
    let id = &top.id;
    match row.as_str() {
        "" => say(&format!(
            "queued {id} (score {}: {}d stale, {} commits)",
            top.score, top.stale, top.churn
        )),
        "-" => say(&format!(
            "{id}: filed through the outbox, nothing queued and no row to watch: inbox-triage files it"
        )),
        r => say(&format!(
            "{id}: filed on its board as {r}, nothing queued: only the board fills the queue, and dispatch pulls it"
        )),
    }
    if !ctx.dry {
        record_pick(ctx, id, &row);
    }
}

/// One line on the picks log: the facet, today, and the board row it was filed as, when it has one.
fn record_pick(ctx: &Ctx, id: &str, row: &str) {
    let now = fleet_base::clock::now();
    let mut rec = Value::obj(vec![
        ("facet", json::text(id)),
        ("day", Value::Num((now / 86400) as f64)),
        ("date", json::text(&fleet_base::clock::utc_z(now)[..10])),
    ]);
    if row.contains(':') {
        rec.put("row", json::text(row));
    }
    if let Err(e) = append(&ctx.picks, &rec.to_json()) {
        say(&format!("{}: {e}", ctx.picks.display()));
    }
}

fn append(f: &Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut fh = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(f)?;
    writeln!(fh, "{line}")
}

/// One coverage row at a time: the first uncovered project's, which stays first, and so its row's
/// cause stays the open one, until the roster covers or excludes it. Then its row retires and the
/// next one files.
fn cover(ctx: &Ctx, roster: &Value) {
    let Ok(gap) = uncovered(ctx, roster) else {
        say("coverage: the roster or the project map is unread, nothing filed or retired");
        return;
    };
    let keep: Vec<String> = gap.iter().map(|(name, _)| roster_cause(name)).collect();
    let mut retire = Command::new("notes");
    retire
        .args(["ptask", "agent-runtime", "--owner", "agent", "retire"])
        .args(["--origin", "research-pick", "--within", "roster:", "--keep"])
        .args(&keep)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    if ctx.dry {
        retire.arg("--dry-run");
    }
    if !fleet_base::status(&mut retire).is_ok_and(|s| s.success()) {
        say("coverage: the roster rows of covered projects were not all retired");
    }
    let Some((name, path)) = gap.first() else {
        return;
    };
    let text = format!(
        "research(roster): add a facet for {name} ({path}) to research-facets.json, or list it under exclude #research #size/s"
    );
    match add(ctx, "agent-runtime", &text, &roster_cause(name)) {
        0 if ctx.dry => say(&format!("coverage: would file a roster row for {name}")),
        0 => say(&format!("coverage: filed a roster row for {name}")),
        3 => say(&format!(
            "coverage: {name} uncovered, a roster row is already open"
        )),
        4 => say(&format!(
            "coverage: {name} uncovered, a roster row went to the outbox for inbox-triage"
        )),
        rc => say(&format!(
            "coverage: {name} uncovered, notes ptask add failed (exit {rc})"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_is_one_plus_the_bit_length() {
        assert_eq!(weight(0), 1);
        assert_eq!(weight(1), 2);
        assert_eq!(weight(15), 5);
        assert_eq!(weight(1054), 12);
    }

    #[test]
    fn a_roster_cause_keeps_notes_alphabet_and_no_double_dash() {
        assert_eq!(roster_cause("my proj--x/y"), "roster:my_proj-_x_y");
        assert_eq!(roster_cause("a.b@c-d"), "roster:a.b@c-d");
    }

    #[test]
    fn the_held_line_names_the_row_and_nothing_else_does() {
        let out = "agent-queue: only the board fills the queue\nheld research-hot -> agent-runtime:ar-7 (dispatch)\n";
        assert_eq!(held_row(out).as_deref(), Some("agent-runtime:ar-7"));
        assert_eq!(held_row("inboxed research-hot -> inbox\n"), None);
        assert_eq!(held_row("held research-hot -> inbox\n"), None);
    }

    #[test]
    fn the_task_names_scope_lenses_and_board() {
        let f = json::parse(
            r#"{"id": "hot", "repo": "~/r", "paths": ["src", "lib"], "board": "b2", "lenses": ["a", "b"]}"#,
        )
        .unwrap();
        assert_eq!(
            task_text(&f),
            "/rigor /stack-review research ~/r src lib, lenses: a, b; findings on the b2 agent board tagged #research/hot"
        );
        let bare = json::parse(r#"{"id": "c", "repo": "/c", "paths": [], "board": "b1"}"#).unwrap();
        assert_eq!(
            task_text(&bare),
            "/rigor /stack-review research /c, lenses: all; findings on the b1 agent board tagged #research/c"
        );
    }

    #[test]
    fn the_last_pick_is_the_latest_day_of_that_facet() {
        let picks = json::values(
            r#"{"facet": "a", "day": 3} {"facet": "b", "day": 9} {"facet": "a", "day": 5} {"facet": "a"}"#,
        );
        assert_eq!(last_pick(&picks, "a"), Some(5));
        assert_eq!(last_pick(&picks, "c"), None);
    }
}
