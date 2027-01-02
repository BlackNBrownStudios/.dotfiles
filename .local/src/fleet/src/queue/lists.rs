//! The queue's listings that run native: `list`, `next` and `show`, over the items engine (items.rs):
//! each reads the item files under the shared queue lock, lets it go once the active files are read, and
//! prints what its bash twin printed. `snap`, `env` and `since_day` are also what the native stats,
//! mix and admission (stats.rs, tallies.rs) and place (rowverbs.rs) read the queue with.
//!
//! `list` reads one snapshot (`snap`): the files of the states asked for, ordered as `--order` says
//! (order.rs), or cut to some keys (`--heads`). With `--sizes`, or no `--json`, each item then joins the
//! size of the board row it works (`sizing_join`), and text mode prints one TSV line each.
//! `show` first lets an active plan item read the `phases:` lines where they sit now (that write takes the
//! lock exclusive), then reads the item's active copy, else its latest done one; with `--sid` it also asks
//! origin (store-sync fresh) when the copy does not name that session.
//!
//! The entry's env checks run first, for every verb: `AGENT_QUEUE_AGE_STEP` (whole minutes),
//! `AGENT_QUEUE_NOW` (a local `YYYY-MM-DDTHH:MM` the aging and the class window read instead of the
//! clock) and `AGENT_QUEUE_MIX_CACHE`.

use super::add::{self, Setting};
use super::addops::die;
use super::reads::setting;
use super::{cli, items, phaseresolve, store};
use fleet_base::call::Call;
use fleet_base::json::{self, Value};
use fleet_base::{clock, output, status};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What `show --sid` exits with when no copy names the session the dispatcher started for the item.
const SHOW_UNSEEN: i32 = 3; // mechanism: the exit code agent-queue's callers branch on, not an operator choice

/// The entry's env: the aging step in minutes, the clock the aging reads (epoch, when the env gives
/// one), and the class mix's cache file.
pub(super) struct Env {
    age_step: String,
    age_now: Option<i64>,
    mix_cache: String,
}

/// The env as the entry reads it, else the exit of the refusal it printed.
pub(super) fn env() -> Result<Env, i32> {
    let step = std::env::var("AGENT_QUEUE_AGE_STEP")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "120".into());
    if !fleet_base::ere::digits(&step) {
        return Err(die(format!(
            "AGENT_QUEUE_AGE_STEP must be whole minutes (0 turns aging off): {step}"
        )));
    }
    let mut age_now = None;
    if let Ok(now) = std::env::var("AGENT_QUEUE_NOW") {
        if is_minute(&now) {
            age_now = Some(clock::local_epoch(&now.replace('T', " ")).ok_or_else(|| {
                die(format!(
                    "AGENT_QUEUE_NOW cannot be read as a local time: {now}"
                ))
            })?);
        }
    }
    let mix_cache = match std::env::var("AGENT_QUEUE_MIX_CACHE") {
        Ok(v) => v,
        Err(_) => {
            let cache = std::env::var("XDG_CACHE_HOME")
                .ok()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| format!("{}/.cache", agent_core::session::home().display()));
            format!("{cache}/agent-queue/mix")
        }
    };
    Ok(Env {
        age_step: step,
        age_now,
        mix_cache,
    })
}

/// The aging clock a listing orders by, None when the env was refused.
pub(crate) fn aging_clock() -> Option<super::order::Age> {
    let env = env().ok()?;
    Some(super::order::Age {
        step: env.age_step.parse().ok()?,
        now: env.age_now.unwrap_or_else(clock::now),
    })
}

/// `^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}$`.
fn is_minute(s: &str) -> bool {
    s.len() == 16
        && s.bytes().enumerate().all(|(i, c)| match i {
            4 | 7 => c == b'-',
            10 => c == b'T',
            13 => c == b':',
            _ => c.is_ascii_digit(),
        })
}

/// A `--since` value as a day: `YYYY-MM-DD` as given, `7d` or `7` as that many days back.
pub(super) fn since_day(v: &str) -> Result<String, i32> {
    if v.len() == 10 && clock::day_num(v).is_some() {
        return Ok(v.to_string());
    }
    let digits = v.strip_suffix('d').unwrap_or(v);
    if (1..=4).contains(&digits.len()) && fleet_base::ere::digits(digits) {
        if let (Ok(n), Some(today)) = (
            digits.parse::<i64>(),
            clock::day_num(&clock::local_day(clock::now())),
        ) {
            return Ok(clock::utc_z((today - n) * 86400)[..10].to_string());
        }
    }
    Err(die(format!(
        "--since is a day (YYYY-MM-DD) or days back (7d or 7), not '{v}'"
    )))
}

/// The states a listing reads, and the one-day or since cut on done.
pub(super) struct Sel {
    pub(super) states: Vec<String>,
    pub(super) date: Option<String>,
    pub(super) since: Option<String>,
}

impl Sel {
    /// The words item-list --order reads the listing's states from.
    fn words(&self) -> String {
        let mut w = self.states.clone();
        if let Some(d) = &self.date {
            w.extend(["--date".into(), d.clone()]);
        }
        if let Some(d) = &self.since {
            w.extend(["--since".into(), d.clone()]);
        }
        w.join(" ")
    }

    fn has(&self, state: &str) -> bool {
        self.states.iter().any(|s| s == state)
    }
}

/// How a snapshot is cut.
pub(super) enum How<'a> {
    /// Whole items in file order, each with what a full listing derives (hold, weight, ready).
    Plain,
    /// Only these keys (space-separated) of each item.
    Heads(&'a str),
    /// Whole items in queue order; `feed` is the file the order's board read goes to.
    Order { brief: bool, feed: Option<&'a Path> },
}

/// The items of `sel` as a listing reads them: the files listed and the active ones read under the
/// shared lock, the done ones after it. The class config is read before the lock, as the mix has always
/// read it.
pub(super) fn snap(s: &Setting, env: &Env, sel: &Sel, how: &How) -> Result<Vec<Value>, i32> {
    let mut more: Vec<String> = Vec::new();
    match how {
        How::Plain => {}
        How::Heads(keys) => more.extend(["--heads".into(), keys.to_string()]),
        How::Order { brief, feed } => {
            if *brief {
                more.push("--brief".into());
            }
            more.extend([
                "--order".into(),
                sel.words(),
                "--age-step".into(),
                env.age_step.clone(),
                "--mix-cache".into(),
                env.mix_cache.clone(),
            ]);
            if let Some(n) = env.age_now {
                more.extend(["--age-now".into(), n.to_string()]);
            }
            if let Some(f) = feed {
                more.extend(["--feed".into(), f.to_string_lossy().into_owned()]);
            }
            if sel.has("queued") {
                if let Some(cfg) = super::glue::class_cfg(false) {
                    more.extend(["--classes".into(), cfg.to_json()]);
                }
            }
        }
    }
    let c = add::call("item-list", &add::world_args(s), more).map_err(die)?;
    let read = cli::read_shared_with(&c, &s.dir, |release| {
        let files = items::files_in(
            &s.dir,
            &sel.states,
            sel.date.as_deref(),
            sel.since.as_deref(),
        );
        if files.is_empty() {
            release();
            return Ok(Vec::new());
        }
        items::list_value(&c, &files.join("\n"), || {
            release();
            Ok(())
        })
    });
    match read {
        Ok(Ok(Ok(v))) => Ok(v),
        Ok(Ok(Err(e))) => {
            super::addops::note(e);
            Err(die("could not read the queue"))
        }
        Ok(Err(rc)) => Err(rc),
        Err(e) => Err(die(e)),
    }
}

/// `notes board --json --id <key>...` over the keys of the rows `items` work (each id once), none when
/// there is no id.
fn board_ids(keys: &[String]) -> Option<String> {
    let mut ids: Vec<&str> = Vec::new();
    for k in keys {
        let id = k.rsplit(':').next().unwrap_or("");
        if !id.is_empty() && !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return None;
    }
    let mut cmd = Command::new("notes");
    cmd.args(["board", "--json"]);
    for id in ids {
        cmd.args(["--id", id]);
    }
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    let out = output(&mut cmd).ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The `size` of each board row in a `notes board --json` read, by `<project>:<id>`; an
/// open row wins over a closed one. A row with no project or id is left out.
fn sizes(feed: &str) -> HashMap<String, Value> {
    let mut by_key = HashMap::new();
    let Some(board) = json::values(feed).into_iter().next() else {
        return by_key;
    };
    let Some(Value::Arr(rows)) = board.get("rows") else {
        return by_key;
    };
    let keyed = |r: &Value| -> Option<String> {
        let (p, i) = (r.at("project"), r.at("id"));
        Some(format!("{}:{}", p.as_str()?, i.as_str()?))
    };
    let open = |r: &Value| matches!(r.at("state").as_str(), Some("open" | "doing"));
    for want_open in [false, true] {
        for r in rows.iter().filter(|r| open(r) == want_open) {
            if let Some(k) = keyed(r) {
                by_key.insert(k, r.at("size").clone());
            }
        }
    }
    by_key
}

/// `items` with each one's `size` read from the board row it works: the one size store. An item with
/// no row, or whose row is gone, keeps the size it was started with. A board
/// that cannot be read joins nothing: the list is still the queue.
fn sizing_join(items: Vec<Value>, feed: Option<String>) -> Vec<Value> {
    let keys: Vec<String> = items
        .iter()
        .filter_map(|i| i.at("row").as_str().map(String::from))
        .collect();
    if keys.is_empty() || !super::writers::on_path("notes") {
        return items;
    }
    let from_feed = feed.filter(|t| !t.is_empty());
    let Some(feed) = from_feed.or_else(|| board_ids(&keys)) else {
        return items;
    };
    let by_key = sizes(&feed);
    items
        .into_iter()
        .map(|mut i| {
            if let Some(size) = i.at("row").as_str().and_then(|r| by_key.get(r)) {
                if size.truthy() {
                    i.put("size", size.clone());
                }
            }
            i
        })
        .collect()
}

/// The text listing: one TSV line an item, grouped by state in the order review, running, queued, done
/// and in queue order inside each group; an empty cell is `-`.
fn table(items: Vec<Value>) -> Result<Vec<String>, String> {
    const ORDER: [&str; 4] = ["review", "running", "queued", "done"];
    let items = json::sort_by(items, |i| {
        match ORDER
            .iter()
            .position(|s| Some(*s) == i.at("state").as_str())
        {
            Some(n) => Value::Num(n as f64),
            None => Value::Null,
        }
    });
    let blank = Value::Str(String::new());
    let mut lines = Vec::new();
    for i in &items {
        let hold = [i.at("hold"), i.at("status"), i.at("session")]
            .into_iter()
            .find(|v| v.truthy())
            .unwrap_or(&blank);
        let cells = [
            i.at("state"),
            i.at("priority"),
            i.at("slug"),
            i.at("project"),
            i.at("mode"),
            hold,
            i.or("tags", &blank),
            i.at("from"),
            i.or("size", &blank),
        ];
        let mut row = Vec::new();
        for c in cells {
            let cell = json::tsv_cell(c)?;
            row.push(if matches!(c, Value::Str(s) if s.is_empty()) {
                "-".to_string()
            } else {
                cell
            });
        }
        lines.push(row.join("\t"));
    }
    Ok(lines)
}

/// What `list` was asked for.
struct ListArgs {
    json_out: bool,
    cached: bool,
    sized: bool,
    brief: bool,
    keys: String,
    state: String,
    sel: Sel,
    queued: Queued,
}

/// Which items of the queued directory a listing prints: those that can start, those something holds, or both.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Queued {
    Startable,
    Held,
    Both,
}

impl Queued {
    fn keeps(self, item: &Value) -> bool {
        match self {
            _ if item.at("state").as_str() != Some("queued") => true,
            Queued::Startable => super::stats::starts(item),
            Queued::Held => !super::stats::starts(item),
            Queued::Both => true,
        }
    }
}

/// The states `--state` names, comma-separated, and which queued items it means: `queued` is what can
/// start, `held` what cannot yet; `active` and `all` print both (ar-12078). None for a word that is no state.
fn states_of(state: &str) -> Option<(Vec<String>, Queued)> {
    let words: Vec<&str> = state.split(',').collect();
    let named = |w: &str| words.contains(&w);
    let known = [
        "queued", "held", "running", "review", "done", "active", "all",
    ];
    if !words.iter().all(|w| known.contains(w)) {
        return None;
    }
    let live = named("active") || named("all");
    let queued = match (live || named("queued"), live || named("held")) {
        (true, false) => Queued::Startable,
        (false, true) => Queued::Held,
        _ => Queued::Both,
    };
    let reads = [
        ("review", live || named("review")),
        ("running", live || named("running")),
        ("queued", live || named("queued") || named("held")),
        ("done", named("all") || named("done")),
    ];
    let states = reads.iter().filter(|r| r.1).map(|r| r.0.to_string());
    Some((states.collect(), queued))
}

/// `list`'s options, and the states `--state` names.
fn list_args(args: &[String]) -> Result<ListArgs, i32> {
    let (mut json_out, mut sized, mut brief, mut cached) = (false, false, false, false);
    let (mut keys, mut state) = (String::new(), "active".to_string());
    let (mut date, mut since) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |what: &str| -> Result<String, i32> {
            it.next()
                .filter(|v| !v.is_empty())
                .cloned()
                .ok_or_else(|| die(format!("{what} needs a value")))
        };
        match a.as_str() {
            "--json" => json_out = true,
            "--sizes" => sized = true,
            // A stale open-PR list answers, refreshed behind the read (glue.rs listed_open).
            "--cached" => cached = true,
            "--brief" => brief = true,
            "--keys" => keys = value(a)?.replace(',', " "),
            "--state" => state = value(a)?,
            "--date" => date = Some(value(a)?),
            "--since" => since = Some(value(a).and_then(|v| since_day(&v))?),
            other => return Err(die(format!("unknown option: {other}"))),
        }
    }
    let Some((states, queued)) = states_of(&state) else {
        return Err(die(
            "--state is queued, held, running, review, done, active or all, or several with commas",
        ));
    };
    // A --keys record is the item's header alone, so nothing has worked out whether it can start.
    if !keys.is_empty() && queued != Queued::Both {
        return Err(die(
            "--keys cannot tell queued from held: ask --state queued,held",
        ));
    }
    let sel = Sel {
        states,
        date,
        since,
    };
    // The text listing always reads the sizes.
    let sized = sized || !json_out;
    if (brief || !keys.is_empty()) && !(json_out && !sized) {
        return Err(die("--brief and --keys are for --json alone: --sizes reads the sizes, which need no body cut either way"));
    }
    Ok(ListArgs {
        json_out,
        cached,
        sized,
        brief,
        keys,
        state,
        sel,
        queued,
    })
}

/// The listing in queue order with each item's size joined from its board row. The order's
/// board read covers every row a live item works, so with no done item listed the sizes join from that
/// read instead of a second one (ar-9524).
fn read_sized(s: &Setting, env: &Env, sel: &Sel) -> Result<Vec<Value>, i32> {
    let feed = (!sel.has("done")).then(feed_open).flatten();
    let path = feed.as_ref().map(feed_path);
    let how = How::Order {
        brief: false,
        feed: path.as_deref(),
    };
    snap(s, env, sel, &how).map(|items| sizing_join(items, feed.map(feed_text)))
}

/// The file the order's board read goes to, unlinked as it is made: a listing a timeout or a TERM stops leaves
/// nothing in the temp dir (ar-10121), and the order writes it by its /dev/fd path.
fn feed_open() -> Option<File> {
    let at = std::env::temp_dir().join(format!("agent-queue-feed-{}", std::process::id()));
    let _ = std::fs::remove_file(&at);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&at)
        .ok();
    let _ = std::fs::remove_file(&at);
    file
}

fn feed_path(f: &File) -> PathBuf {
    PathBuf::from(format!("/dev/fd/{}", f.as_raw_fd()))
}

/// What the order wrote to the feed; empty when it wrote nothing.
fn feed_text(mut f: File) -> String {
    let mut text = String::new();
    if f.rewind().is_ok() {
        let _ = f.read_to_string(&mut text);
    }
    text
}

/// Each open item's `lands` field (`landing::field`) from the newest night fleet-bench scored in
/// `bench` (the bench store, as `bench::progress::dir` reads it); none while no night has.
fn put_lands(items: &mut [Value], bench: &Path) {
    use super::landing;
    if !items.iter().any(|i| i.str_at("state") != "done") {
        return;
    }
    let scores = landing::newest(bench);
    for i in items.iter_mut().filter(|i| i.str_at("state") != "done") {
        let Some(queued) = clock::iso_epoch(i.str_at("queued")) else {
            continue;
        };
        if let Some(f) = landing::field(&scores, i.str_at("project"), queued) {
            i.put("lands", Value::Str(f));
        }
    }
}

/// The listing as `--json` prints it, one item a line, `lands` put on the open ones unless `--keys`
/// picked the fields.
fn print_json(mut items: Vec<Value>, lands: bool) -> i32 {
    if lands {
        put_lands(
            &mut items,
            &agent_core::store::env_dir("FLEET_BENCH_DIR", "bench"),
        );
    }
    super::reads::print(&items.iter().map(Value::to_json).collect::<Vec<_>>());
    0
}

/// `agent-queue list [--json] [--sizes] [--cached] [--brief] [--keys K,K] [--state S] [--date D] [--since V]`.
pub fn list(args: &[String]) -> i32 {
    let env = match env() {
        Ok(e) => e,
        Err(rc) => return rc,
    };
    let a = match list_args(args) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    let s = match setting() {
        Ok(s) if a.cached => s.with_stale_pr(),
        Ok(s) => s,
        Err(rc) => return rc,
    };
    // A queue that cannot be read is a failure, never an empty list: a reader that acts on what is
    // missing (plans_orphaned) would read every item as gone.
    let items = if a.sized {
        read_sized(&s, &env, &a.sel)
    } else if a.keys.is_empty() {
        snap(
            &s,
            &env,
            &a.sel,
            &How::Order {
                brief: a.brief,
                feed: None,
            },
        )
    } else {
        snap(&s, &env, &a.sel, &How::Heads(&a.keys))
    };
    let mut items = match items {
        Ok(i) => i,
        Err(rc) => return rc,
    };
    items.retain(|i| a.queued.keeps(i));
    if a.json_out {
        return print_json(items, a.keys.is_empty());
    }
    if items.is_empty() {
        super::reads::print(&[format!(
            "queue: nothing {}",
            a.state
                .replacen("active", "queued, running or review", 1)
                .replace(',', " or ")
        )]);
        return 0;
    }
    match table(items) {
        Ok(lines) => {
            super::reads::print(&lines);
            0
        }
        Err(e) => die(e),
    }
}

/// `agent-queue next [--json]`: the first queued item with no hold, its file or (`--json`) the item;
/// exit 1 when none can start.
pub fn next(args: &[String]) -> i32 {
    let env = match env() {
        Ok(e) => e,
        Err(rc) => return rc,
    };
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let sel = Sel {
        states: vec!["queued".into()],
        date: None,
        since: None,
    };
    let items = match snap(
        &s,
        &env,
        &sel,
        &How::Order {
            brief: false,
            feed: None,
        },
    ) {
        Ok(i) => i,
        Err(rc) => return rc,
    };
    let Some(first) = items.iter().find(|i| matches!(i.at("hold"), Value::Null)) else {
        return 1;
    };
    if args.first().map(String::as_str) == Some("--json") {
        super::reads::print(&[first.to_json()]);
    } else {
        super::reads::print(&[first.at("file").text()]);
    }
    0
}

/// What `show` prints for one item.
enum Shown {
    Json(Value),
    Text {
        state: String,
        file: String,
        body: Vec<u8>,
    },
}

/// What `show` was asked for.
#[derive(Clone, Copy)]
struct Ask<'a> {
    slug: &'a str,
    sid: Option<&'a str>,
    json_out: bool,
}

/// One pass of show's read under the shared lock.
enum Pass {
    /// An exit, said already.
    Rc(i32),
    /// No copy, or none naming the session: origin may have it.
    Stale,
    /// The item (none when nothing is there), and the exit it ends with.
    Got(Option<Shown>, i32),
}

/// `agent-queue show <slug> [--json [--sizes]] [--sid <id>]`: the item's active copy, else its latest
/// done one. `--sid` asks for the copy a session works: one that does not name it also reads origin, then
/// the latest done copy that names it; when none does and the session is the run fleet-dispatch started
/// for this item, it exits 3 (SHOW_UNSEEN), still printing an older copy when there is one.
pub fn show(args: &[String]) -> i32 {
    if let Err(rc) = env() {
        return rc;
    }
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        return die("usage: agent-queue show <slug>");
    };
    let (mut json_out, mut sized, mut sid) = (false, false, String::new());
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json_out = true,
            "--sizes" => sized = true,
            "--sid" => match it.next().filter(|v| !v.is_empty()) {
                Some(v) => sid = v.clone(),
                None => return die("--sid needs a value"),
            },
            _ => return die("usage: agent-queue show <slug> [--json [--sizes]] [--sid <id>]"),
        }
    }
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    match show_in(&s, slug, json_out, sized, &sid) {
        Ok(rc) => rc,
        Err(e) => die(e),
    }
}

fn show_in(s: &Setting, slug: &str, json_out: bool, sized: bool, sid: &str) -> Result<i32, String> {
    let ask = Ask {
        slug,
        sid: (!sid.is_empty()).then_some(sid),
        json_out,
    };
    let (shown, rc) = match read_shown(s, &ask)? {
        Ok(got) => got,
        Err(rc) => return Ok(rc),
    };
    let Some(shown) = shown else {
        return Ok(super::addops::die(format!("no item: {slug}")));
    };
    match shown {
        Shown::Json(v) if sized => {
            let joined = sizing_join(vec![v], None);
            super::reads::print(&[joined[0].to_json()]);
        }
        Shown::Json(v) => super::reads::print(&[v.to_json()]),
        Shown::Text { state, file, body } => {
            let mut out = std::io::stdout().lock();
            let _ = write!(out, "state: {state}\nfile: {file}\n");
            let _ = out.write_all(&body);
        }
    }
    Ok(rc)
}

/// The copy `show` reads for `ask`, none when there is none, with the exit it ends on; `Err` is an
/// exit said already. An active plan item's phases resolve first.
fn read_shown(s: &Setting, ask: &Ask) -> Result<Result<(Option<Shown>, i32), i32>, String> {
    let (dir, slug) = (s.dir.as_path(), ask.slug);
    let world = add::world_args(s);
    let c = add::call("find", &world, vec![])?;
    let ch = add::call("find", &world, vec!["--held".into()])?;
    if let Some(rc) = resolve_phases(s, &world, &c, &ch, slug)? {
        return Ok(Err(rc));
    }
    // An item this clone lacks may be on origin, and a copy that does not name the --sid session is the
    // same case: a hit never reads origin, a miss costs one fetch (ar-8035, ar-9389).
    let first = cli::read_shared_with(&c, dir, |release| pass(&ch, dir, ask, true, release))?;
    let mut pass2 = match first {
        Err(rc) => return Ok(Err(rc)),
        Ok(p) => p?,
    };
    if matches!(pass2, Pass::Stale) {
        fresh_item(dir, slug);
        let again = cli::read_shared_with(&c, dir, |release| pass(&ch, dir, ask, false, release))?;
        pass2 = match again {
            Err(rc) => return Ok(Err(rc)),
            Ok(p) => p?,
        };
    }
    Ok(match pass2 {
        Pass::Rc(rc) => Err(rc),
        Pass::Stale => Err(1),
        Pass::Got(shown, rc) => Ok((shown, rc)),
    })
}

/// Item `slug` as `show <slug> --json` prints it, read in process; None wherever that exits non-zero
/// (no item, an unreadable queue, a bad setting).
pub(super) fn item_json(slug: &str) -> Option<Value> {
    env().ok()?;
    let s = setting().ok()?;
    let ask = Ask {
        slug,
        sid: None,
        json_out: true,
    };
    match read_shown(&s, &ask) {
        Ok(Ok((Some(Shown::Json(v)), 0))) => Some(v),
        _ => None,
    }
}

/// The shared-lock read: find the item (`any` finished copy), and when it is the copy asked for, load what
/// is printed. On the `first` pass a miss, or a copy that does not name `sid`, is `Stale`; the second pass
/// finds with the session and checks it is not the run fleet-dispatch started for this item.
fn pass(ch: &Call, dir: &Path, ask: &Ask, first: bool, release: &dyn Fn()) -> Result<Pass, String> {
    let Ask {
        slug,
        sid,
        json_out,
    } = *ask;
    let f = match cli::find_item(ch, dir, slug, true, if first { None } else { sid })? {
        Err(rc) => return Ok(Pass::Rc(rc)),
        Ok(f) => f,
    };
    let unnamed = match (&f, sid) {
        (None, _) => true,
        (Some(f), Some(sid)) => !store::names_sid(f, sid),
        (Some(_), None) => false,
    };
    if first && unnamed {
        return Ok(Pass::Stale);
    }
    let mut rc = 0;
    if let Some(sid) = sid.filter(|_| unnamed) {
        let mine = std::env::var("AGENT_QUEUE_SID").is_ok_and(|v| v == sid)
            && std::env::var("AGENT_QUEUE_ITEM").is_ok_and(|v| v == slug);
        if mine {
            super::addops::note(format!("{slug}: no copy here or on origin names {sid}, the run fleet-dispatch started for it; its start has not reached this clone"));
            if f.is_none() {
                return Ok(Pass::Rc(SHOW_UNSEEN));
            }
            rc = SHOW_UNSEEN;
        }
    }
    let Some(f) = f else {
        return Ok(Pass::Got(None, rc));
    };
    Ok(match load(ch, dir, &f, json_out, release)? {
        Ok(shown) => Pass::Got(Some(shown), rc),
        Err(rc) => Pass::Rc(rc),
    })
}

/// What `show` prints of item file `f`, read before the lock goes; `Err` is the exit of a file that
/// reads as no item.
fn load(
    ch: &Call,
    dir: &Path,
    f: &Path,
    json_out: bool,
    release: &dyn Fn(),
) -> Result<Result<Shown, i32>, String> {
    let name = f.to_string_lossy();
    if json_out {
        return Ok(items::one_value(ch, &name, || {
            release();
            Ok(())
        })?
        .map(Shown::Json)
        .ok_or(1));
    }
    let body = std::fs::read(f);
    let state = store::state_of(dir, &name);
    release();
    Ok(body
        .map(|body| Shown::Text {
            state,
            file: name.into_owned(),
            body,
        })
        .map_err(|_| 1))
}

/// An active plan item reads `phases:` where its lines sit now: that write takes the lock exclusive.
/// `Some` is an exit.
fn resolve_phases(
    s: &Setting,
    world: &[String],
    c: &Call,
    ch: &Call,
    slug: &str,
) -> Result<Option<i32>, String> {
    let dir = s.dir.as_path();
    if !dir.is_dir() {
        return Ok(None);
    }
    let Ok(Some(f)) = cli::find_item(c, dir, slug, false, None)? else {
        return Ok(None);
    };
    if store::header(&f, "plan").is_none_or(|k| k.is_empty()) {
        return Ok(None);
    }
    let lock = match cli::take_exclusive(c, dir)? {
        Ok(l) => l,
        Err(rc) => return Ok(Some(rc)),
    };
    let wrote = match cli::find_item(ch, dir, slug, false, None)? {
        Ok(Some(f)) => {
            let more = vec![f.to_string_lossy().into_owned(), "--held".into()];
            phaseresolve::run(&add::call("phases-resolve", world, more)?)? == 0
        }
        _ => false,
    };
    drop(lock);
    if wrote {
        crate::store::sync_after(dir);
    }
    Ok(None)
}

/// Bring this clone's copy of `slug` up to origin (`store-sync fresh`) before a caller decides on it: run
/// outside the queue lock, for a queue under the agent store only, and never from the store's own hook.
pub(super) fn fresh_item(dir: &Path, slug: &str) {
    let under = |d: &Path| format!("{}/", d.display());
    if !under(dir).starts_with(&under(&agent_core::store::root()))
        || std::env::var("AGENT_STORE_HOOK").is_ok_and(|v| !v.is_empty())
        || !slug.starts_with(|c: char| c.is_ascii_alphanumeric())
    {
        return;
    }
    let _ = status(
        Command::new("store-sync")
            .args(["fresh", slug])
            .env("AGENT_STORE_HOOK", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
}

/// The header keys `dropped` reads of each done item.
const DROPPED_KEYS: &str =
    "slug title status end_reason finished cancelled_by cancel_as cancel_why";

/// Whether a done item was dropped: closed cancelled and not handed back to its board (`return`
/// stamps `end_reason: returned`, and its row runs again, so it is not out of the live list).
fn is_dropped(i: &Value) -> bool {
    i.at("status").as_str() == Some("cancelled") && i.at("end_reason").as_str() != Some("returned")
}

/// `agent-queue dropped [--since V] [--json]`: the items closed without a run (`cancel`, `drop`),
/// newest first, as TSV `finished<TAB>slug<TAB>by<TAB>as<TAB>why<TAB>title`; `--since` (a day,
/// `Nd` or `N`, default 7d) bounds the done days read. The list store contract's `dropped`
/// (~/.local/src/docs/stores.md); a returned item is back on its board, so it is not listed.
pub fn dropped(args: &[String]) -> i32 {
    let env = match env() {
        Ok(e) => e,
        Err(rc) => return rc,
    };
    let (json_out, since) = match dropped_args(args) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let sel = Sel {
        states: vec!["done".into()],
        date: None,
        since: Some(since),
    };
    let mut items = match snap(&s, &env, &sel, &How::Heads(DROPPED_KEYS)) {
        Ok(i) => i,
        Err(rc) => return rc,
    };
    items.retain(is_dropped);
    let finished = |i: &Value| i.at("finished").as_str().unwrap_or("").to_string();
    items.sort_by_key(|i| std::cmp::Reverse(finished(i)));
    if json_out {
        super::reads::print(&items.iter().map(Value::to_json).collect::<Vec<_>>());
        return 0;
    }
    match items
        .iter()
        .map(dropped_line)
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(lines) => {
            super::reads::print(&lines);
            0
        }
        Err(e) => die(e),
    }
}

/// `dropped`'s flags: `--json`, and `--since` read as the first done day (7d when absent).
fn dropped_args(args: &[String]) -> Result<(bool, String), i32> {
    let (mut json_out, mut since) = (false, "7d".to_string());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json_out = true,
            "--since" => match it.next().filter(|v| !v.is_empty()) {
                Some(v) => since = v.clone(),
                None => return Err(die("--since needs a value")),
            },
            _ => {
                return Err(die(
                    "usage: agent-queue dropped [--since YYYY-MM-DD|Nd|N] [--json]",
                ))
            }
        }
    }
    Ok((json_out, since_day(&since)?))
}

/// One dropped item as its TSV line, "-" for an empty cell.
fn dropped_line(i: &Value) -> Result<String, String> {
    let keys = [
        "finished",
        "slug",
        "cancelled_by",
        "cancel_as",
        "cancel_why",
        "title",
    ];
    let cells = keys
        .iter()
        .map(|k| json::tsv_cell(i.at(k)).map(|c| if c.is_empty() { "-".into() } else { c }))
        .collect::<Result<Vec<String>, _>>()?;
    Ok(cells.join("\t"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_is_what_can_start_and_held_is_the_rest() {
        let q = |s: &str| states_of(s).map(|(d, q)| (d.join(" "), q));
        assert_eq!(q("queued"), Some(("queued".into(), Queued::Startable)));
        assert_eq!(q("held"), Some(("queued".into(), Queued::Held)));
        assert_eq!(q("queued,held"), Some(("queued".into(), Queued::Both)));
        assert_eq!(q("running"), Some(("running".into(), Queued::Both)));
        assert_eq!(
            q("active"),
            Some(("review running queued".into(), Queued::Both))
        );
        assert_eq!(q("parked"), None);
        assert_eq!(q("queued,"), None);
        let items = vals(concat!(
            r#"{"state":"queued","hold":null}"#,
            r#"{"state":"queued","hold":"not before 2099-01-01"}"#,
            r#"{"state":"queued","hold":null,"outside_hold":"file x"}"#,
            r#"{"state":"running","hold":null}"#
        ));
        let kept = |q: Queued| items.iter().map(|i| q.keeps(i)).collect::<Vec<_>>();
        assert_eq!(kept(Queued::Startable), [true, false, false, true]);
        assert_eq!(kept(Queued::Held), [false, true, true, true]);
        assert_eq!(kept(Queued::Both), [true; 4]);
    }

    fn vals(text: &str) -> Vec<Value> {
        json::values(text)
    }

    #[test]
    fn the_cuts_are_for_json_alone_and_a_header_listing_cannot_tell_held_from_queued() {
        let ok = |words: &str| {
            let args: Vec<String> = words.split_whitespace().map(String::from).collect();
            list_args(&args).is_ok()
        };
        assert!(ok("--json --keys slug") && ok("--json --brief"));
        assert!(!ok("--keys slug") && !ok("--brief"));
        assert!(!ok("--json --sizes --brief"));
        assert!(!ok("--json --state queued --keys slug"));
        assert!(!ok("--json --state held --keys slug"));
        assert!(ok("--json --state queued,held --keys slug"));
        assert!(!ok("--state parked"));
    }

    #[test]
    fn a_minute_is_the_clock_the_entry_hands_down() {
        assert!(is_minute("2026-12-19T14:18"));
        assert!(!is_minute("2026-12-19T14:18:00"));
        assert!(!is_minute("2026-12-19 14:18"));
        assert!(!is_minute("2026-1x-19T14:18"));
    }

    #[test]
    fn since_takes_a_day_as_given_and_refuses_the_rest() {
        assert_eq!(since_day("2026-12-01"), Ok("2026-12-01".to_string()));
        assert!(since_day("yesterday").is_err());
        assert!(since_day("12345d").is_err());
        assert!(since_day("").is_err());
    }

    #[test]
    fn sizes_let_an_open_row_win_over_a_closed_one() {
        let feed = r#"{"rows":[
            {"project":"p","id":"p-1","state":"done","size":"s"},
            {"project":"p","id":"p-1","state":"open","size":"m"},
            {"project":"p","id":"p-2","state":"done","size":"l"},
            {"id":"p-3","state":"open","size":"m"}]}"#;
        let by = sizes(feed);
        assert_eq!(by.len(), 2);
        assert_eq!(by["p:p-1"].to_json(), "\"m\"");
        assert_eq!(by["p:p-2"].to_json(), "\"l\"");
        assert!(sizes("").is_empty());
        assert!(sizes("{}").is_empty());
    }

    #[test]
    fn the_table_groups_by_state_and_dashes_an_empty_cell() {
        let items = vals(
            r##"{"state":"done","priority":"normal","slug":"d","project":"p","mode":"oneshot","status":"ok","tags":"","from":"x"}
            {"state":"queued","priority":"high","slug":"q","project":"p","mode":"plan","tags":"#a","from":"y","size":"m"}
            {"state":"review","priority":"low","slug":"r","project":"p","mode":"oneshot","session":"s1","from":"z","size":"s"}"##,
        );
        let lines = table(items).unwrap();
        assert_eq!(
            lines,
            [
                "review\tlow\tr\tp\toneshot\ts1\t-\tz\ts",
                "queued\thigh\tq\tp\tplan\t-\t#a\ty\tm",
                "done\tnormal\td\tp\toneshot\tok\t-\tx\t-",
            ]
        );
    }

    #[test]
    fn the_table_escapes_a_tab_and_refuses_a_nested_cell() {
        let ok = table(vals(r#"{"state":"queued","slug":"a\tb"}"#)).unwrap();
        assert!(ok[0].contains("a\\tb"));
        assert!(table(vals(r#"{"state":"queued","slug":"a","tags":["x"]}"#)).is_err());
    }

    #[test]
    fn an_open_item_gets_its_lands_field_from_the_newest_night_and_a_done_one_none() {
        use crate::queue::landing::{self, Est, Score};
        let dir = std::env::temp_dir().join(format!("lands-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut items = vals(concat!(
            r#"{"state":"queued","project":"p","queued":"2026-12-29T10:00:00Z"}"#,
            r#"{"state":"done","project":"p","queued":"2026-12-29T10:00:00Z"}"#,
            r#"{"state":"running","project":"q","queued":"2026-12-29T10:00:00Z"}"#
        ));
        put_lands(&mut items, &dir);
        assert!(
            items.iter().all(|i| i.get("lands").is_none()),
            "no night scored yet"
        );
        let shown = Score {
            t: 1,
            project: "p".into(),
            n: 40,
            by_p85: 34,
            n_usual: 40,
            by_usual: 20,
            now: Some(Est {
                usual_s: 600,
                p85_s: 3600,
                n: 40,
            }),
        };
        std::fs::write(dir.join(landing::FILE), shown.to_json() + "\n").unwrap();
        put_lands(&mut items, &dir);
        let lands: Vec<&str> = items.iter().map(|i| i.str_at("lands")).collect();
        assert_eq!(lands, ["2026-12-29T11:00:00Z", "", landing::NO_ESTIMATE]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn days_back_count_from_today() {
        let today = clock::day_num(&clock::local_day(clock::now())).unwrap();
        let week = clock::utc_z((today - 7) * 86400)[..10].to_string();
        assert_eq!(since_day("7d"), Ok(week.clone()));
        assert_eq!(since_day("7"), Ok(week));
        assert!(since_day("").is_err());
    }
}
